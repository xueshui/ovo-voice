namespace VoxMesh.Client.Services;

/// <summary>
/// 信令地址工具：补全 ws:// 前缀、为 IPv6 地址补方括号，并从 ws(s) 地址推导 HTTP 基地址。
/// 支持 ws://203.0.113.10:8126/ws 与 ws://[2001:db8::1]:8126/ws。
/// </summary>
public static class ServerAddress
{
    public static string Normalize(string raw)
    {
        var url = (raw ?? string.Empty).Trim();
        if (url.Length == 0)
        {
            throw new ArgumentException("请填写服务器地址");
        }

        var scheme = "ws";
        var rest = url;
        var schemeEnd = url.IndexOf("://", StringComparison.Ordinal);
        if (schemeEnd >= 0)
        {
            scheme = url[..schemeEnd].ToLowerInvariant();
            if (scheme is not ("ws" or "wss"))
            {
                throw new ArgumentException("地址需以 ws:// 或 wss:// 开头");
            }
            rest = url[(schemeEnd + 3)..];
        }

        var cut = rest.IndexOfAny(new[] { '/', '?', '#' });
        var authority = cut < 0 ? rest : rest[..cut];
        var tail = cut < 0 ? string.Empty : rest[cut..];
        if (authority.Length == 0)
        {
            throw new ArgumentException("地址缺少主机名");
        }

        if (!authority.StartsWith('['))
        {
            var firstColon = authority.IndexOf(':');
            var lastColon = authority.LastIndexOf(':');
            if (firstColon != lastColon)
            {
                // 未加方括号的 IPv6，整体作为地址补方括号
                authority = "[" + authority + "]";
            }
        }
        if (tail.Length == 0)
        {
            tail = "/ws";
        }
        return scheme + "://" + authority + tail;
    }

    /// <summary>把 ws(s) 地址转换为 HTTP 基地址；无法解析时返回空字符串。</summary>
    public static string ToHttpBase(string raw)
    {
        string url;
        try
        {
            url = Normalize(raw);
        }
        catch (ArgumentException)
        {
            return string.Empty;
        }

        if (url.StartsWith("wss://", StringComparison.OrdinalIgnoreCase))
        {
            url = "https://" + url[6..];
        }
        else if (url.StartsWith("ws://", StringComparison.OrdinalIgnoreCase))
        {
            url = "http://" + url[5..];
        }
        var index = url.LastIndexOf("/ws", StringComparison.Ordinal);
        if (index > 0 && index == url.Length - 3)
        {
            url = url[..index];
        }
        return url.TrimEnd('/');
    }
}
