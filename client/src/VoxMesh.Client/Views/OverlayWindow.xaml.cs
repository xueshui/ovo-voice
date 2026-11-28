using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;

namespace VoxMesh.Client.Views;

/// <summary>
/// 屏幕左侧垂直居中的频道悬浮窗：无外框、透明背景，只显示头像与名字；置顶、不抢焦点、
/// 不进入任务栏，点击穿透到下层窗口。成员说话状态来自服务端广播，谁说话谁高亮。
/// </summary>
public partial class OverlayWindow : Window
{
    private const int GwlExstyle = -20;
    private const int WsExTransparent = 0x00000020;
    private const int WsExToolWindow = 0x00000080;
    private const int WsExNoActivate = 0x08000000;

    /// <summary>与屏幕左边缘的间距。</summary>
    private const double LeftMargin = 18;

    public OverlayWindow()
    {
        InitializeComponent();
        SourceInitialized += (_, _) => MakeClickThrough();
        Loaded += (_, _) => PositionLeftCenter();
        // 成员增减、显示/隐藏都会改变内容尺寸，重新垂直居中。
        SizeChanged += (_, _) => PositionLeftCenter();
    }

    private void PositionLeftCenter()
    {
        var area = SystemParameters.WorkArea;
        Left = area.Left + LeftMargin;
        Top = area.Top + Math.Max(0, (area.Height - ActualHeight) / 2);
    }

    private void MakeClickThrough()
    {
        var handle = new WindowInteropHelper(this).Handle;
        var style = GetWindowLong(handle, GwlExstyle);
        SetWindowLong(handle, GwlExstyle, style | WsExTransparent | WsExToolWindow | WsExNoActivate);
        BringToFront();
    }

    /// <summary>主窗口激活时重新置顶，避免同为置顶层时被压在下面。</summary>
    public void BringToFront()
    {
        var handle = new WindowInteropHelper(this).Handle;
        if (handle != IntPtr.Zero)
        {
            SetWindowPos(handle, new IntPtr(-1), 0, 0, 0, 0, SwpNoMove | SwpNoSize | SwpNoActivate);
        }
    }

    private const int SwpNoMove = 0x0002;
    private const int SwpNoSize = 0x0001;
    private const int SwpNoActivate = 0x0010;

    [DllImport("user32.dll")]
    private static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, int flags);

    [DllImport("user32.dll", EntryPoint = "GetWindowLong")]
    private static extern int GetWindowLong(IntPtr hWnd, int nIndex);

    [DllImport("user32.dll", EntryPoint = "SetWindowLong")]
    private static extern int SetWindowLong(IntPtr hWnd, int nIndex, int dwNewLong);
}
