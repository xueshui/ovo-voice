using System.Collections.Concurrent;
using System.Globalization;
using System.IO;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Windows.Data;
using System.Windows.Media.Imaging;

namespace VoxMesh.Client.Common;

/// <summary>
/// 带本地磁盘缓存的图片加载器：首次按 URL 下载后落盘，后续启动直接读本地文件。
/// 自定义头像/头图的 URL 带版本参数，版本变化即视为新资源；同时按文件时间做兜底过期。
/// 内存缓存有条目上限，磁盘缓存有总大小上限并定期清理，避免长时间运行持续占用内存与磁盘。
/// </summary>
public sealed class CachedImageConverter : IValueConverter
{
    private const int MaxMemoryEntries = 128;
    private const long MaxDiskBytes = 64L * 1024 * 1024;
    private static readonly TimeSpan DiskCleanupInterval = TimeSpan.FromMinutes(30);
    private static readonly TimeSpan PresetTtl = TimeSpan.FromDays(30);
    private static readonly TimeSpan CustomTtl = TimeSpan.FromMinutes(10);
    private static readonly TimeSpan MaxDiskAge = TimeSpan.FromDays(30);

    private static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(3) };
    private static readonly ConcurrentDictionary<string, CacheEntry> Memory = new();
    private static readonly string CacheDir = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "OVO", "image-cache");
    private static long _lastDiskCleanupTicks;

    private sealed class CacheEntry
    {
        public required BitmapImage? Image { get; init; }
        public long LastUsedTicks { get; set; }
    }

    public object? Convert(object value, Type targetType, object parameter, CultureInfo culture)
    {
        if (value is not string url || string.IsNullOrWhiteSpace(url))
        {
            return null;
        }
        // 本地文件（如创建房间时选择的头图预览）直接读取，不走网络缓存
        if (File.Exists(url))
        {
            return LoadFile(url);
        }
        var now = Environment.TickCount64;
        if (Memory.TryGetValue(url, out var cached))
        {
            cached.LastUsedTicks = now;
            return cached.Image;
        }
        var image = Load(url);
        Memory[url] = new CacheEntry { Image = image, LastUsedTicks = now };
        TrimMemory();
        return image;
    }

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) =>
        throw new NotSupportedException();

    /// <summary>超过上限时按最近使用时间淘汰较早的一半条目，避免解码后的位图无限累积。</summary>
    private static void TrimMemory()
    {
        if (Memory.Count <= MaxMemoryEntries)
        {
            return;
        }
        var excess = Memory.Count - MaxMemoryEntries / 2;
        foreach (var pair in Memory.OrderBy(p => p.Value.LastUsedTicks).Take(excess))
        {
            Memory.TryRemove(pair.Key, out _);
        }
    }

    private static BitmapImage? Load(string url)
    {
        try
        {
            Directory.CreateDirectory(CacheDir);
            CleanupDiskIfNeeded();
            var key = System.Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(url))).ToLowerInvariant();
            var file = Path.Combine(CacheDir, key + ".img");
            var custom = url.Contains("/api/guilds/", StringComparison.OrdinalIgnoreCase) ||
                         url.Contains("/api/avatars/", StringComparison.OrdinalIgnoreCase);
            var ttl = custom ? CustomTtl : PresetTtl;
            var fresh = File.Exists(file) && DateTime.UtcNow - File.GetLastWriteTimeUtc(file) < ttl;
            if (!fresh)
            {
                var bytes = Http.GetByteArrayAsync(url).GetAwaiter().GetResult();
                File.WriteAllBytes(file, bytes);
            }
            if (!File.Exists(file))
            {
                return null;
            }
            return LoadFile(file);
        }
        catch
        {
            return null;
        }
    }

    /// <summary>每半小时最多清理一次：先删过期文件，再按最久未用顺序删到总大小上限以内。</summary>
    private static void CleanupDiskIfNeeded()
    {
        var now = DateTime.UtcNow;
        var last = Interlocked.Read(ref _lastDiskCleanupTicks);
        if (last != 0 && now - new DateTime(last, DateTimeKind.Utc) < DiskCleanupInterval)
        {
            return;
        }
        Interlocked.Exchange(ref _lastDiskCleanupTicks, now.Ticks);
        try
        {
            var files = new DirectoryInfo(CacheDir).GetFiles("*.img");
            long total = 0;
            foreach (var file in files)
            {
                if (now - file.LastWriteTimeUtc > MaxDiskAge)
                {
                    try
                    {
                        file.Delete();
                    }
                    catch
                    {
                        // 单个文件被占用时跳过
                    }
                    continue;
                }
                total += file.Length;
            }
            if (total <= MaxDiskBytes)
            {
                return;
            }
            foreach (var file in files.OrderBy(f => f.LastWriteTimeUtc))
            {
                if (total <= MaxDiskBytes)
                {
                    break;
                }
                try
                {
                    total -= file.Length;
                    file.Delete();
                }
                catch
                {
                    // 单个文件被占用时跳过
                }
            }
        }
        catch
        {
            // 缓存目录清理失败不影响图片加载
        }
    }

    private static BitmapImage? LoadFile(string path)
    {
        try
        {
            var bitmap = new BitmapImage();
            bitmap.BeginInit();
            bitmap.CacheOption = BitmapCacheOption.OnLoad;
            bitmap.CreateOptions = BitmapCreateOptions.IgnoreImageCache;
            bitmap.UriSource = new Uri(path);
            bitmap.EndInit();
            bitmap.Freeze();
            return bitmap;
        }
        catch
        {
            return null;
        }
    }
}
