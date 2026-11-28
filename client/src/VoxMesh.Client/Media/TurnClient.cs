using System.Collections.Concurrent;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using VoxMesh.Client.Models;

namespace VoxMesh.Client.Media;

/// <summary>
/// 极简 TURN 客户端（RFC 5766）：一次 Allocate，媒体用 Send/Data Indication 中继。
/// 支持 UDP 与 TCP 传输、长期凭证认证、权限与 Refresh 保活。
/// </summary>
public sealed class TurnAllocation : IDisposable
{
    private const uint MagicCookie = 0x2112A442;
    private const ushort AttrUsername = 0x0006;
    private const ushort AttrMessageIntegrity = 0x0008;
    private const ushort AttrErrorCode = 0x0009;
    private const ushort AttrRealm = 0x0014;
    private const ushort AttrNonce = 0x0015;
    private const ushort AttrXorPeer = 0x0012;
    private const ushort AttrData = 0x0013;
    private const ushort AttrXorRelayed = 0x0016;
    private const ushort AttrRequestedTransport = 0x0019;
    private const ushort AttrLifetime = 0x000D;

    private const ushort MethodAllocate = 0x0003;
    private const ushort MethodRefresh = 0x0004;
    private const ushort MethodCreatePermission = 0x0008;
    private const ushort TypeSendIndication = 0x0016;
    private const ushort TypeDataIndication = 0x0017;

    private readonly Transport _transport;
    private readonly string _username;
    private readonly string _password;
    private readonly ConcurrentDictionary<string, TaskCompletionSource<StunMessage>> _pending = new();
    private readonly ConcurrentDictionary<string, DateTime> _permissions = new();
    private readonly object _sendLock = new();
    private readonly CancellationTokenSource _cts = new();
    private string _realm = "";
    private string _nonce = "";
    private byte[] _key = Array.Empty<byte>();
    private bool _disposed;

    public IPEndPoint RelayEndPoint => RelayField;
    public string TransportName => _transport.Name;

    /// <summary>收到 TURN 中继数据：对端地址 + 媒体负载。</summary>
    public event Action<IPEndPoint, byte[]>? DataReceived;

    private TurnAllocation(Transport transport, IPEndPoint relay, string username, string password,
        string realm, string nonce, byte[] key)
    {
        _transport = transport;
        RelayField = relay;
        _username = username;
        _password = password;
        _realm = realm;
        _nonce = nonce;
        _key = key;
        _transport.Message += OnTransportMessage;
        _ = Task.Run(KeepAliveLoop);
    }

    /// <summary>按 UDP 优先、TCP 备用的顺序尝试 iceServers 中的 turn 地址。</summary>
    public static async Task<TurnAllocation> AllocateAsync(IceServerDto server, TimeSpan timeout,
        CancellationToken token)
    {
        var urls = new List<string>();
        foreach (var url in server.Urls ?? new List<string>())
        {
            if (!url.StartsWith("turn:", StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (url.Contains("transport=tcp", StringComparison.OrdinalIgnoreCase))
            {
                urls.Add(url);
            }
        }
        foreach (var url in server.Urls ?? new List<string>())
        {
            if (!url.StartsWith("turn:", StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (!url.Contains("transport=tcp", StringComparison.OrdinalIgnoreCase))
            {
                urls.Add(url);
            }
        }
        // 先 UDP 后 TCP
        urls.Sort((a, b) =>
            (a.Contains("transport=tcp") ? 1 : 0) - (b.Contains("transport=tcp") ? 1 : 0));

        Exception? last = null;
        foreach (var url in urls)
        {
            try
            {
                return await AllocateOneAsync(url, server.Username ?? "", server.Credential ?? "", timeout, token)
                    .ConfigureAwait(false);
            }
            catch (Exception ex)
            {
                last = ex;
            }
        }
        throw last ?? new InvalidOperationException("没有可用的 TURN 地址");
    }

    private static async Task<TurnAllocation> AllocateOneAsync(string url, string username, string password,
        TimeSpan timeout, CancellationToken token)
    {
        var uri = ParseTurnUrl(url);
        var host = uri.Host;
        var port = uri.Port;
        var useTcp = url.Contains("transport=tcp", StringComparison.OrdinalIgnoreCase);
        var addresses = await Dns.GetHostAddressesAsync(host, token).ConfigureAwait(false);
        if (addresses.Length == 0)
        {
            throw new IOException("TURN 域名无法解析");
        }
        var address = addresses.FirstOrDefault(a => a.AddressFamily == AddressFamily.InterNetworkV6) ?? addresses[0];
        var server = new IPEndPoint(address, port);

        var transport = useTcp ? (Transport)new TcpTransport(server) : new UdpTransport(server);
        await transport.StartAsync(token).ConfigureAwait(false);

        try
        {
            var allocate = new TurnAllocation(transport, new IPEndPoint(address, 0), username, password,
                "", "", Array.Empty<byte>());
            using var timeoutCts = CancellationTokenSource.CreateLinkedTokenSource(token);
            timeoutCts.CancelAfter(timeout);

            var response = await allocate.RequestAsync(MethodAllocate,
                new List<(ushort, byte[])>
                {
                    (AttrRequestedTransport, new byte[] { 17, 0, 0, 0 }),
                    (AttrLifetime, UInt32Bytes(600)),
                }, false, timeoutCts.Token).ConfigureAwait(false);

            if (IsError(response.Type))
            {
                var code = ErrorCode(response);
                if (code != 401)
                {
                    throw new IOException("TURN Allocate 失败：" + code);
                }
                allocate._realm = Encoding.UTF8.GetString(Get(response, AttrRealm) ?? Array.Empty<byte>());
                allocate._nonce = Encoding.UTF8.GetString(Get(response, AttrNonce) ?? Array.Empty<byte>());
                allocate._key = LongTermKey(username, allocate._realm, password);

                response = await allocate.RequestAsync(MethodAllocate,
                    new List<(ushort, byte[])>
                    {
                        (AttrRequestedTransport, new byte[] { 17, 0, 0, 0 }),
                        (AttrLifetime, UInt32Bytes(600)),
                    }, true, timeoutCts.Token).ConfigureAwait(false);

                if (IsError(response.Type))
                {
                    throw new IOException("TURN 认证失败：" + ErrorCode(response));
                }
            }

            var relayValue = Get(response, AttrXorRelayed);
            if (relayValue is null)
            {
                throw new IOException("TURN 响应缺少中继地址");
            }
            var relay = DecodeXorAddress(relayValue, response.TransactionId);
            allocate.SetRelay(relay);
            return allocate;
        }
        catch
        {
            transport.Dispose();
            throw;
        }
    }

    private void SetRelay(IPEndPoint relay)
    {
        // RelayEndPoint 为只读属性，实际值在构造时占位，这里通过字段替换由调用方读取新实例。
        RelayField = relay;
    }

    private IPEndPoint RelayField = new(IPAddress.Any, 0);

    private async Task<StunMessage> RequestAsync(ushort method, List<(ushort, byte[])> attrs, bool auth,
        CancellationToken token, IPEndPoint? xorPeer = null)
    {
        var tid = Random12();
        var all = new List<(ushort, byte[])>(attrs);
        if (xorPeer is not null)
        {
            all.Add((AttrXorPeer, EncodeXorAddress(xorPeer, tid)));
        }
        if (auth)
        {
            all.Add((AttrUsername, Encoding.UTF8.GetBytes(_username)));
            all.Add((AttrRealm, Encoding.UTF8.GetBytes(_realm)));
            all.Add((AttrNonce, Encoding.UTF8.GetBytes(_nonce)));
        }
        var message = Build(method, tid, all, auth ? _key : null);
        var tcs = _pending.GetOrAdd(Convert.ToHexString(tid), _ => new TaskCompletionSource<StunMessage>(
            TaskCreationOptions.RunContinuationsAsynchronously));
        _transport.Send(message);
        try
        {
            return await tcs.Task.WaitAsync(token).ConfigureAwait(false);
        }
        finally
        {
            _pending.TryRemove(Convert.ToHexString(tid), out _);
        }
    }

    public void Send(IPEndPoint peer, ReadOnlySpan<byte> payload)
    {
        if (_disposed || RelayField.Port == 0)
        {
            return;
        }
        var attrs = new List<(ushort, byte[])>
        {
            (AttrData, payload.ToArray()),
        };
        var tid = Random12();
        attrs.Insert(0, (AttrXorPeer, EncodeXorAddress(peer, tid)));
        var message = Build(TypeSendIndication, tid, attrs, null);
        _transport.Send(message);
    }

    public void EnsurePermission(IPEndPoint peer)
    {
        if (_disposed)
        {
            return;
        }
        var key = peer.Address.ToString();
        if (_permissions.TryGetValue(key, out var at) && DateTime.UtcNow - at < TimeSpan.FromMinutes(3))
        {
            return;
        }
        _permissions[key] = DateTime.UtcNow;
        _ = Task.Run(async () =>
        {
            try
            {
                using var cts = CancellationTokenSource.CreateLinkedTokenSource(_cts.Token);
                cts.CancelAfter(TimeSpan.FromSeconds(5));
                var attrs = new List<(ushort, byte[])>();
                await AuthRequestAsync(MethodCreatePermission, attrs, cts.Token, peer).ConfigureAwait(false);
            }
            catch
            {
                _permissions.TryRemove(key, out _);
            }
        });
    }

    private async Task<StunMessage> AuthRequestAsync(ushort method, List<(ushort, byte[])> attrs,
        CancellationToken token, IPEndPoint? xorPeer = null)
    {
        var response = await RequestAsync(method, attrs, true, token, xorPeer).ConfigureAwait(false);
        if (IsError(response.Type) && ErrorCode(response) == 438)
        {
            _nonce = Encoding.UTF8.GetString(Get(response, AttrNonce) ?? Array.Empty<byte>());
            response = await RequestAsync(method, attrs, true, token, xorPeer).ConfigureAwait(false);
        }
        return response;
    }

    private async Task KeepAliveLoop()
    {
        while (!_cts.IsCancellationRequested)
        {
            try
            {
                await Task.Delay(TimeSpan.FromSeconds(120), _cts.Token).ConfigureAwait(false);
                using var cts = CancellationTokenSource.CreateLinkedTokenSource(_cts.Token);
                cts.CancelAfter(TimeSpan.FromSeconds(6));
                await AuthRequestAsync(MethodRefresh,
                    new List<(ushort, byte[])> { (AttrLifetime, UInt32Bytes(600)) }, cts.Token)
                    .ConfigureAwait(false);
                foreach (var pair in _permissions)
                {
                    if (DateTime.UtcNow - pair.Value > TimeSpan.FromMinutes(3) &&
                        IPAddress.TryParse(pair.Key, out var ip))
                    {
                        EnsurePermission(new IPEndPoint(ip, 0));
                    }
                }
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch
            {
                // 下一轮继续保活
            }
        }
    }

    private void OnTransportMessage(byte[] data)
    {
        if (!TryParse(data, out var message))
        {
            return;
        }
        if (message.Type == TypeDataIndication)
        {
            var peerValue = Get(message, AttrXorPeer);
            var payload = Get(message, AttrData);
            if (peerValue is not null && payload is not null)
            {
                var peer = DecodeXorAddress(peerValue, message.TransactionId);
                try
                {
                    DataReceived?.Invoke(peer, payload);
                }
                catch
                {
                    // 回调异常不影响 TURN 收包
                }
            }
            return;
        }
        var key = Convert.ToHexString(message.TransactionId);
        if (_pending.TryGetValue(key, out var tcs))
        {
            tcs.TrySetResult(message);
        }
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }
        _disposed = true;
        _cts.Cancel();
        _transport.Dispose();
        foreach (var pair in _pending)
        {
            pair.Value.TrySetCanceled();
        }
        _pending.Clear();
    }

    // ---------- STUN 编解码 ----------

    /// <summary>手工解析 turn:host:port / turn:[ipv6]:port，避免 Uri 对非标准 scheme 的差异。</summary>
    private static (string Host, int Port) ParseTurnUrl(string url)
    {
        var value = url.Trim();
        if (value.StartsWith("turn:", StringComparison.OrdinalIgnoreCase))
        {
            value = value[5..];
        }
        int query = value.IndexOf('?');
        if (query >= 0)
        {
            value = value[..query];
        }
        string host;
        string portText;
        if (value.StartsWith('['))
        {
            int end = value.IndexOf(']');
            if (end < 0)
            {
                throw new FormatException("TURN 地址格式错误: " + url);
            }
            host = value[1..end];
            portText = value[(end + 1)..].TrimStart(':');
        }
        else
        {
            int colon = value.LastIndexOf(':');
            if (colon <= 0)
            {
                throw new FormatException("TURN 地址缺少端口: " + url);
            }
            host = value[..colon];
            portText = value[(colon + 1)..];
        }
        if (!int.TryParse(portText, out var port) || port <= 0 || port > 65535)
        {
            throw new FormatException("TURN 端口无效: " + url);
        }
        return (host, port);
    }

    private sealed class StunMessage
    {
        public ushort Type;
        public byte[] TransactionId = new byte[12];
        public Dictionary<ushort, byte[]> Attributes = new();
    }

    private static bool TryParse(byte[] data, out StunMessage message)
    {
        message = new StunMessage();
        if (data.Length < 20 || ReadU16(data, 0) == 0)
        {
            return false;
        }
        var length = ReadU16(data, 2);
        if (20 + length > data.Length)
        {
            return false;
        }
        message.Type = ReadU16(data, 0);
        Buffer.BlockCopy(data, 8, message.TransactionId, 0, 12);
        int offset = 20;
        int end = 20 + length;
        while (offset + 4 <= end)
        {
            var type = ReadU16(data, offset);
            var len = ReadU16(data, offset + 2);
            if (offset + 4 + len > end)
            {
                break;
            }
            var value = new byte[len];
            Buffer.BlockCopy(data, offset + 4, value, 0, len);
            message.Attributes[type] = value;
            offset += 4 + ((len + 3) & ~3);
        }
        return true;
    }

    private static byte[] Build(ushort type, byte[] tid, List<(ushort, byte[])> attrs, byte[]? key)
    {
        int attrLength = 0;
        foreach (var attr in attrs)
        {
            attrLength += 4 + ((attr.Item2.Length + 3) & ~3);
        }
        int total = 20 + attrLength + (key is null ? 0 : 24);
        var message = new byte[total];
        WriteU16(message, 0, type);
        WriteU16(message, 2, (ushort)(attrLength + (key is null ? 0 : 24)));
        WriteU32(message, 4, MagicCookie);
        Buffer.BlockCopy(tid, 0, message, 8, 12);

        int offset = 20;
        foreach (var attr in attrs)
        {
            WriteU16(message, offset, attr.Item1);
            WriteU16(message, offset + 2, (ushort)attr.Item2.Length);
            Buffer.BlockCopy(attr.Item2, 0, message, offset + 4, attr.Item2.Length);
            offset += 4 + ((attr.Item2.Length + 3) & ~3);
        }

        if (key is not null)
        {
            using var hmac = new HMACSHA1(key);
            var hash = hmac.ComputeHash(message, 0, offset);
            WriteU16(message, offset, AttrMessageIntegrity);
            WriteU16(message, offset + 2, 20);
            Buffer.BlockCopy(hash, 0, message, offset + 4, 20);
        }
        return message;
    }

    private static byte[] EncodeXorAddress(IPEndPoint endpoint, byte[] tid)
    {
        var ip = endpoint.Address;
        var isV6 = ip.AddressFamily == AddressFamily.InterNetworkV6;
        var value = new byte[4 + (isV6 ? 16 : 4)];
        value[1] = (byte)(isV6 ? 0x02 : 0x01);
        var port = (ushort)(endpoint.Port ^ (ushort)(MagicCookie >> 16));
        value[2] = (byte)(port >> 8);
        value[3] = (byte)port;
        var address = ip.GetAddressBytes();
        if (isV6)
        {
            var mask = new byte[16];
            WriteU32(mask, 0, MagicCookie);
            Buffer.BlockCopy(tid, 0, mask, 4, 12);
            for (int i = 0; i < 16; i++)
            {
                value[4 + i] = (byte)(address[i] ^ mask[i]);
            }
        }
        else
        {
            value[4] = (byte)(address[0] ^ 0x21);
            value[5] = (byte)(address[1] ^ 0x12);
            value[6] = (byte)(address[2] ^ 0xA4);
            value[7] = (byte)(address[3] ^ 0x42);
        }
        return value;
    }

    private static IPEndPoint DecodeXorAddress(byte[] value, byte[] tid)
    {
        if (value.Length < 8)
        {
            throw new IOException("TURN 地址属性长度异常");
        }
        var isV6 = value[1] == 0x02;
        var port = (ushort)(((value[2] << 8) | value[3]) ^ (ushort)(MagicCookie >> 16));
        if (isV6)
        {
            var address = new byte[16];
            var mask = new byte[16];
            WriteU32(mask, 0, MagicCookie);
            Buffer.BlockCopy(tid, 0, mask, 4, Math.Min(12, tid.Length));
            for (int i = 0; i < 16 && i + 4 < value.Length; i++)
            {
                address[i] = (byte)(value[4 + i] ^ mask[i]);
            }
            return new IPEndPoint(new IPAddress(address), port);
        }
        if (value.Length < 8)
        {
            throw new IOException("TURN IPv4 地址属性长度异常");
        }
        var v4 = new byte[]
        {
            (byte)(value[4] ^ 0x21),
            (byte)(value[5] ^ 0x12),
            (byte)(value[6] ^ 0xA4),
            (byte)(value[7] ^ 0x42),
        };
        return new IPEndPoint(new IPAddress(v4), port);
    }

    private static bool IsError(ushort type) => (type & 0x0110) == 0x0110;

    private static int ErrorCode(StunMessage message)
    {
        var value = Get(message, AttrErrorCode);
        if (value is null || value.Length < 4)
        {
            return 0;
        }
        return (value[2] & 0x07) * 100 + (value[3] & 0x7F);
    }

    private static byte[]? Get(StunMessage message, ushort type) =>
        message.Attributes.TryGetValue(type, out var value) ? value : null;

    private static byte[] LongTermKey(string username, string realm, string password)
    {
        using var md5 = MD5.Create();
        return md5.ComputeHash(Encoding.UTF8.GetBytes(username + ":" + realm + ":" + password));
    }

    private static byte[] Random12()
    {
        var buffer = new byte[12];
        RandomNumberGenerator.Fill(buffer);
        return buffer;
    }

    private static uint ReadU32(byte[] data, int offset) =>
        (uint)((data[offset] << 24) | (data[offset + 1] << 16) | (data[offset + 2] << 8) | data[offset + 3]);

    private static ushort ReadU16(byte[] data, int offset) => (ushort)((data[offset] << 8) | data[offset + 1]);

    private static void WriteU16(byte[] data, int offset, ushort value)
    {
        data[offset] = (byte)(value >> 8);
        data[offset + 1] = (byte)value;
    }

    private static void WriteU32(byte[] data, int offset, uint value)
    {
        data[offset] = (byte)(value >> 24);
        data[offset + 1] = (byte)(value >> 16);
        data[offset + 2] = (byte)(value >> 8);
        data[offset + 3] = (byte)value;
    }

    private static byte[] UInt32Bytes(uint value) => new[]
    {
        (byte)(value >> 24), (byte)(value >> 16), (byte)(value >> 8), (byte)value,
    };

    // ---------- 传输层 ----------

    private abstract class Transport : IDisposable
    {
        public abstract string Name { get; }
        public event Action<byte[]>? Message;

        protected void Raise(byte[] data) => Message?.Invoke(data);

        public abstract Task StartAsync(CancellationToken token);
        public abstract void Send(byte[] data);
        public abstract void Dispose();

        protected static void ReadExactly(Stream stream, byte[] buffer, int count)
        {
            int read = 0;
            while (read < count)
            {
                int n = stream.Read(buffer, read, count - read);
                if (n <= 0)
                {
                    throw new IOException("TURN TCP 连接已关闭");
                }
                read += n;
            }
        }

        public static int PaddedLength(int length) => (length + 3) & ~3;
    }

    private sealed class UdpTransport : Transport
    {
        private readonly IPEndPoint _server;
        private Socket? _socket;
        private CancellationTokenSource? _cts;

        public UdpTransport(IPEndPoint server) => _server = server;

        public override string Name => "udp";

        public override Task StartAsync(CancellationToken token)
        {
            _socket = new Socket(_server.AddressFamily, SocketType.Dgram, ProtocolType.Udp);
            _socket.Connect(_server);
            _cts = CancellationTokenSource.CreateLinkedTokenSource(token);
            _ = Task.Run(ReceiveLoop);
            return Task.CompletedTask;
        }

        private async Task ReceiveLoop()
        {
            var buffer = new byte[65535];
            var socket = _socket;
            var cts = _cts;
            if (socket is null || cts is null)
            {
                return;
            }
            socket.ReceiveTimeout = 250;
            while (!cts.IsCancellationRequested)
            {
                try
                {
                    int n = socket.Receive(buffer);
                    if (n > 0)
                    {
                        var copy = new byte[n];
                        Buffer.BlockCopy(buffer, 0, copy, 0, n);
                        Raise(copy);
                    }
                }
                catch (SocketException ex) when (ex.SocketErrorCode == SocketError.TimedOut ||
                                                 ex.SocketErrorCode == SocketError.WouldBlock)
                {
                    // 定期检查取消
                }
                catch
                {
                    return;
                }
            }
        }

        public override void Send(byte[] data)
        {
            try
            {
                _socket?.Send(data);
            }
            catch
            {
                // 丢包由媒体层容忍
            }
        }

        public override void Dispose()
        {
            _cts?.Cancel();
            _socket?.Dispose();
            _socket = null;
        }
    }

    private sealed class TcpTransport : Transport
    {
        private readonly IPEndPoint _server;
        private TcpClient? _client;
        private NetworkStream? _stream;
        private CancellationTokenSource? _cts;

        public TcpTransport(IPEndPoint server) => _server = server;

        public override string Name => "tcp";

        public override async Task StartAsync(CancellationToken token)
        {
            _client = new TcpClient(_server.AddressFamily) { NoDelay = true };
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
            timeout.CancelAfter(TimeSpan.FromSeconds(6));
            await _client.ConnectAsync(_server.Address, _server.Port, timeout.Token).ConfigureAwait(false);
            // 中继 TCP 走小缓冲 + NoDelay，减少 Nagle/队列带来的额外时延
            try
            {
                _client.SendBufferSize = 64 * 1024;
                _client.ReceiveBufferSize = 64 * 1024;
            }
            catch
            {
                // 个别系统不允许调整时忽略
            }
            _stream = _client.GetStream();
            _cts = CancellationTokenSource.CreateLinkedTokenSource(token);
            _ = Task.Run(ReadLoop);
        }

        private async Task ReadLoop()
        {
            var stream = _stream;
            var cts = _cts;
            if (stream is null || cts is null)
            {
                return;
            }
            var header = new byte[20];
            while (!cts.IsCancellationRequested)
            {
                try
                {
                    ReadExactly(stream, header, 20);
                    int length = (header[2] << 8) | header[3];
                    int padded = PaddedLength(length);
                    var body = new byte[padded];
                    if (padded > 0)
                    {
                        ReadExactly(stream, body, padded);
                    }
                    var message = new byte[20 + padded];
                    Buffer.BlockCopy(header, 0, message, 0, 20);
                    Buffer.BlockCopy(body, 0, message, 20, padded);
                    Raise(message);
                }
                catch
                {
                    return;
                }
            }
        }

        public override void Send(byte[] data)
        {
            try
            {
                _stream?.Write(data, 0, data.Length);
            }
            catch
            {
                // 连接断开后由保活/重建处理
            }
        }

        public override void Dispose()
        {
            _cts?.Cancel();
            _client?.Dispose();
            _client = null;
            _stream = null;
        }
    }
}
