using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace VoxMesh.Client.Media;

/// <summary>可选的音频设备：Id 为空表示跟随系统默认。</summary>
public sealed record AudioDeviceOption(string Id, string Name)
{
    // 下拉框收起时直接显示设备名，而不是记录类型的默认文本
    public override string ToString() => Name;
}

/// <summary>
/// 系统音频设备枚举：扬声器走 WASAPI endpoint，麦克风走 Windows 采集设备列表（WaveIn/MME，序号即设备号）。
/// 枚举失败时返回空列表，由界面回退到「与系统一致」。
/// </summary>
public static class AudioDeviceCatalog
{
    public static List<AudioDeviceOption> RenderDevices()
    {
        var list = new List<AudioDeviceOption>();
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            foreach (var device in enumerator.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active))
            {
                try
                {
                    list.Add(new AudioDeviceOption(device.ID, device.FriendlyName));
                }
                finally
                {
                    device.Dispose();
                }
            }
        }
        catch
        {
            // 没有音频子系统时保持空列表
        }
        return list;
    }

    public static List<AudioDeviceOption> CaptureDevices()
    {
        var list = new List<AudioDeviceOption>();
        try
        {
            var count = WaveIn.DeviceCount;
            for (var i = 0; i < count; i++)
            {
                try
                {
                    var caps = WaveIn.GetCapabilities(i);
                    list.Add(new AudioDeviceOption(i.ToString(), caps.ProductName));
                }
                catch
                {
                    // 单个设备枚举失败时跳过
                }
            }
        }
        catch
        {
            // 没有采集设备时保持空列表
        }
        return list;
    }
}
