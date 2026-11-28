using System.IO;
using System.Net.WebSockets;
using System.Text;
using System.Text.Json;
using VoxMesh.Client.Models;

namespace VoxMesh.Client.Services;

/// <summary>
/// 信令传输层：只负责 WebSocket 连接、收发 JSON，不持有房间状态。
/// 复用 8KB 缓冲区，避免每条消息分配新数组。
/// </summary>
public sealed class SignalingClient : IAsyncDisposable
{
    private static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web);

    private ClientWebSocket _socket = new();
    private readonly SemaphoreSlim _sendGate = new(1, 1);
    private CancellationTokenSource? _cts;
    private int _disconnected;

    public event Action<ProtocolMessage>? MessageReceived;
    public event Action<string?>? Disconnected;

    public bool IsConnected => _socket.State == WebSocketState.Open;

    public async Task ConnectAsync(string url, CancellationToken cancellationToken = default)
    {
        if (_socket.State is WebSocketState.Closed or WebSocketState.Aborted)
        {
            _socket.Dispose();
            _socket = new ClientWebSocket();
        }
        Interlocked.Exchange(ref _disconnected, 0);
        _cts?.Dispose();
        _cts = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        await _socket.ConnectAsync(new Uri(url), _cts.Token).ConfigureAwait(false);
        _ = Task.Run(() => ReceiveLoopAsync(_cts.Token), CancellationToken.None);
    }

    private async Task ReceiveLoopAsync(CancellationToken token)
    {
        var socket = _socket;
        var buffer = new byte[8 * 1024];
        using var frame = new MemoryStream(8 * 1024);
        string? reason = null;

        try
        {
            while (!token.IsCancellationRequested && socket.State == WebSocketState.Open)
            {
                frame.SetLength(0);
                WebSocketReceiveResult result;
                do
                {
                    result = await socket.ReceiveAsync(new ArraySegment<byte>(buffer), token).ConfigureAwait(false);
                    if (result.MessageType == WebSocketMessageType.Close)
                    {
                        reason = "服务器关闭了连接";
                        return;
                    }
                    frame.Write(buffer, 0, result.Count);
                    if (frame.Length > 256 * 1024)
                    {
                        reason = "收到超大消息，已断开";
                        return;
                    }
                }
                while (!result.EndOfMessage);

                var message = JsonSerializer.Deserialize<ProtocolMessage>(
                    frame.GetBuffer().AsSpan(0, (int)frame.Length), JsonOptions);
                if (message?.Type is not null)
                {
                    MessageReceived?.Invoke(message);
                }
            }
        }
        catch (OperationCanceledException)
        {
            reason ??= "连接已关闭";
        }
        catch (Exception ex)
        {
            reason = ex.Message;
        }
        finally
        {
            if (Interlocked.Exchange(ref _disconnected, 1) == 0)
            {
                Disconnected?.Invoke(reason);
            }
        }
    }

    public async Task SendAsync(object payload, CancellationToken cancellationToken = default)
    {
        if (_socket.State != WebSocketState.Open)
        {
            throw new InvalidOperationException("尚未连接信令服务器");
        }
        var bytes = JsonSerializer.SerializeToUtf8Bytes(payload, JsonOptions);
        await _sendGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            await _socket.SendAsync(bytes, WebSocketMessageType.Text, true, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _sendGate.Release();
        }
    }

    public async Task DisconnectAsync()
    {
        _cts?.Cancel();
        if (_socket.State == WebSocketState.Open)
        {
            try
            {
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(2));
                await _socket.CloseAsync(WebSocketCloseStatus.NormalClosure, "bye", timeout.Token).ConfigureAwait(false);
            }
            catch
            {
                // 正常关闭失败时忽略，交给 Dispose 释放
            }
        }
    }

    public async ValueTask DisposeAsync()
    {
        await DisconnectAsync().ConfigureAwait(false);
        _socket.Dispose();
        _cts?.Dispose();
        _sendGate.Dispose();
    }
}
