using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Drawing = System.Drawing;
using Forms = System.Windows.Forms;
using Application = System.Windows.Application;
using VoxMesh.Client.ViewModels;
using VoxMesh.Client.Services;

namespace VoxMesh.Client.Views;

public partial class MainWindow : Window
{
    private OverlayWindow? _overlay;
    private Forms.NotifyIcon? _tray;
    /// <summary>托盘右键菜单展示时借用的隐藏宿主窗口（主窗口隐藏时也能弹出）。</summary>
    private Window? _trayMenuHost;
    private bool _exiting;
    private bool _cleaned;
    private DispatcherTimer? _roomDragTimer;
    private int _roomDragIndex = -1;
    private bool _roomDragging;

    public MainWindow()
    {
        InitializeComponent();
    }

    private void KickMember_Click(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.MenuItem { DataContext: MemberItem member } &&
            DataContext is MainViewModel vm)
        {
            vm.KickMemberCommand.Execute(member);
        }
    }

    private void RemoveRoom_Click(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.MenuItem { Tag: string guildId } && DataContext is MainViewModel vm)
        {
            vm.RemoveGuildCommand.Execute(guildId);
        }
    }

    private void DissolveRoomMenu_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
        {
            vm.DissolveGuildCommand.Execute(null);
        }
    }

    private void RoomList_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        _roomDragging = false;
        _roomDragIndex = RoomIndexAt(e.GetPosition(RoomListItems));
        if (_roomDragIndex < 0)
        {
            return;
        }
        _roomDragTimer?.Stop();
        // 长按 450ms 后进入拖动排序，短按仍是点击进入房间
        _roomDragTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(450) };
        _roomDragTimer.Tick += (_, _) =>
        {
            _roomDragTimer?.Stop();
            if (!_roomDragging && _roomDragIndex >= 0)
            {
                _roomDragging = true;
                RoomListItems.CaptureMouse();
            }
        };
        _roomDragTimer.Start();
    }

    private void RoomList_PreviewMouseMove(object sender, System.Windows.Input.MouseEventArgs e)
    {
        if (!_roomDragging || _roomDragIndex < 0 || DataContext is not MainViewModel vm)
        {
            return;
        }
        if (e.LeftButton != MouseButtonState.Pressed)
        {
            EndRoomDrag(false);
            return;
        }
        var target = RoomIndexAt(e.GetPosition(RoomListItems));
        var rooms = vm.Session.MyGuilds;
        if (target >= 0 && target != _roomDragIndex && target < rooms.Count)
        {
            rooms.Move(_roomDragIndex, target);
            _roomDragIndex = target;
        }
    }

    private void RoomList_PreviewMouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        if (_roomDragging)
        {
            EndRoomDrag(true);
            e.Handled = true;
            return;
        }
        _roomDragTimer?.Stop();
        _roomDragIndex = -1;
    }

    private void EndRoomDrag(bool save)
    {
        _roomDragTimer?.Stop();
        _roomDragging = false;
        _roomDragIndex = -1;
        RoomListItems.ReleaseMouseCapture();
        if (save && DataContext is MainViewModel vm)
        {
            vm.SaveGuildOrder();
        }
    }

    private int RoomIndexAt(System.Windows.Point point)
    {
        var hit = RoomListItems.InputHitTest(point) as DependencyObject;
        while (hit is not null and not ContentPresenter)
        {
            hit = VisualTreeHelper.GetParent(hit);
        }
        return hit is ContentPresenter presenter
            ? RoomListItems.ItemContainerGenerator.IndexFromContainer(presenter)
            : -1;
    }

    // 悬浮窗与主窗口共享同一个 ViewModel；主窗口关闭时自动销毁。
    private void MainWindow_Loaded(object sender, RoutedEventArgs e)
    {
        InitTray();

        if (DataContext is not MainViewModel vm)
        {
            return;
        }

        _overlay = new OverlayWindow
        {
            DataContext = vm,
        };
        _overlay.Show();
        _overlay.BringToFront();
        Activated += (_, _) => _overlay?.BringToFront();

        // 退出登录 / 令牌失效回到登录页时清空密码框，避免残留上一次的圆点
        vm.Session.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(VoiceSession.StageState) &&
                vm.Session.StageState == "connect")
            {
                PasswordInput.Password = "";
            }
            else if (args.PropertyName is nameof(VoiceSession.IsMuted) or nameof(VoiceSession.IsConnected))
            {
                UpdateTrayMenu();
            }
        };

        // 启动自动登录（设置默认开启）
        vm.TryStartAutoLogin();
    }

    private void InitTray()
    {
        if (_tray is not null)
        {
            return;
        }

        Drawing.Icon icon;
        try
        {
            var path = Environment.ProcessPath ?? Application.ResourceAssembly.Location;
            icon = Drawing.Icon.ExtractAssociatedIcon(path) ?? Drawing.SystemIcons.Application;
        }
        catch
        {
            icon = Drawing.SystemIcons.Application;
        }

        _tray = new Forms.NotifyIcon
        {
            Icon = icon,
            Text = "OVO - 连接你我",
            Visible = true,
        };
        // 右键托盘图标时弹出 WPF 自绘菜单，风格与应用内深色菜单一致
        _tray.MouseUp += (_, e) =>
        {
            if (e.Button == Forms.MouseButtons.Right)
            {
                ShowTrayMenu();
            }
        };
        _tray.DoubleClick += (_, _) => ShowMainWindow();
        _tray.BalloonTipClicked += (_, _) => ShowMainWindow();
    }

    /// <summary>托盘右键菜单：显示主界面 / 静音（取消静音）/ 退出。</summary>
    private void ShowTrayMenu()
    {
        UpdateTrayMenu();

        // 主窗口隐藏时没有可用的展示宿主，用 1×1 的隐藏窗口承载弹出菜单
        if (_trayMenuHost is null)
        {
            _trayMenuHost = new Window
            {
                Width = 1,
                Height = 1,
                Left = -32000,
                Top = -32000,
                WindowStyle = WindowStyle.None,
                ShowInTaskbar = false,
                ShowActivated = false,
                AllowsTransparency = true,
                Background = System.Windows.Media.Brushes.Transparent,
                ResizeMode = ResizeMode.NoResize,
            };
            _trayMenuHost.Show();
        }

        var vm = DataContext as MainViewModel;
        var connected = vm?.Session.IsConnected == true;
        var muted = vm?.Session.IsMuted == true;

        // 宿主窗口跟随光标，保证弹出菜单落在光标所在显示器上
        var cursor = Forms.Cursor.Position;
        var dpi = VisualTreeHelper.GetDpi(_trayMenuHost!);
        _trayMenuHost!.Left = cursor.X / dpi.DpiScaleX;
        _trayMenuHost.Top = cursor.Y / dpi.DpiScaleY;

        var menu = new System.Windows.Controls.ContextMenu
        {
            PlacementTarget = _trayMenuHost,
            Placement = System.Windows.Controls.Primitives.PlacementMode.MousePoint,
        };
        var showItem = new System.Windows.Controls.MenuItem { Header = "显示主界面" };
        showItem.Click += (_, _) => ShowMainWindow();
        var muteItem = new System.Windows.Controls.MenuItem
        {
            Header = muted ? "取消静音" : "静音",
            IsEnabled = connected,
        };
        muteItem.Click += (_, _) => ToggleMuteFromTray();
        var exitItem = new System.Windows.Controls.MenuItem { Header = "退出" };
        exitItem.Click += (_, _) => ExitApplication();
        menu.Items.Add(showItem);
        menu.Items.Add(muteItem);
        menu.Items.Add(new Separator());
        menu.Items.Add(exitItem);
        menu.IsOpen = true;
    }

    /// <summary>同步托盘提示文字（菜单文案在弹出时按当前状态生成）。</summary>
    private void UpdateTrayMenu()
    {
        if (_tray is null)
        {
            return;
        }
        var vm = DataContext as MainViewModel;
        bool connected = vm?.Session.IsConnected == true;
        bool muted = vm?.Session.IsMuted == true;
        _tray.Text = muted && connected ? "OVO - 已静音" : "OVO - 连接你我";
    }

    private void ToggleMuteFromTray()
    {
        if (DataContext is MainViewModel vm && vm.Session.IsConnected)
        {
            vm.ToggleMuteCommand.Execute(null);
        }
        UpdateTrayMenu();
    }

    private void ShowMainWindow()
    {
        ShowInTaskbar = true;
        Show();
        if (WindowState == WindowState.Minimized)
        {
            WindowState = WindowState.Normal;
        }
        Activate();
        Topmost = true;
        Topmost = false;
        _overlay?.BringToFront();
    }

    private void HideToTray()
    {
        ShowInTaskbar = false;
        Hide();
        if (_tray?.Visible == true)
        {
            _tray.ShowBalloonTip(1500, "OVO 仍在运行",
                "点击托盘图标可重新打开；右键托盘图标可静音或退出。", Forms.ToolTipIcon.Info);
        }
    }

    private void ExitApplication()
    {
        _exiting = true;
        Cleanup();
        Application.Current.Shutdown();
    }

    private void Cleanup()
    {
        if (_cleaned)
        {
            return;
        }
        _cleaned = true;
        _tray?.Dispose();
        _tray = null;
        try
        {
            _trayMenuHost?.Close();
        }
        catch
        {
            // 窗口已关闭时忽略
        }
        _trayMenuHost = null;
        try
        {
            _overlay?.Close();
        }
        catch
        {
            // 窗口已关闭时忽略
        }
        _overlay = null;
        (DataContext as MainViewModel)?.Dispose();
    }

    private void TitleBar_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.LeftButton == MouseButtonState.Pressed)
        {
            try
            {
                DragMove();
            }
            catch (InvalidOperationException)
            {
                // 系统对话框等场景下 DragMove 可能抛异常，忽略即可
            }
        }
    }

    // 圆角窗口需要手动裁剪内容，避免背景图溢出圆角
    private void RootBorder_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        RootBorder.Clip = new RectangleGeometry(
            new Rect(0, 0, RootBorder.ActualWidth, RootBorder.ActualHeight), 22, 22);
    }

    private void PasswordInput_PasswordChanged(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm && sender is System.Windows.Controls.PasswordBox box)
        {
            vm.Password = box.Password;
        }
    }

    /// <summary>右键菜单：复制图片/头像地址。</summary>
    private void CopyImageUrl_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as System.Windows.Controls.MenuItem)?.Tag is string text && !string.IsNullOrWhiteSpace(text))
        {
            try
            {
                System.Windows.Clipboard.SetText(text);
            }
            catch
            {
                // 剪贴板被占用时忽略
            }
        }
    }

    /// <summary>右键菜单：复制成员昵称。</summary>
    private void CopyMemberName_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as System.Windows.Controls.MenuItem)?.DataContext is MemberItem member &&
            !string.IsNullOrWhiteSpace(member.Name))
        {
            try
            {
                System.Windows.Clipboard.SetText(member.Name);
            }
            catch
            {
                // 剪贴板被占用时忽略
            }
        }
    }

    /// <summary>右键菜单：使用该头像。</summary>
    private void UseAvatarOption_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm &&
            (sender as System.Windows.Controls.MenuItem)?.DataContext is AvatarOption option)
        {
            vm.SelectAvatarCommand.Execute(option);
        }
    }

    /// <summary>右键菜单：使用该头图。</summary>
    private void UseHeaderOption_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm &&
            (sender as System.Windows.Controls.MenuItem)?.DataContext is HeaderOption option)
        {
            vm.SelectHeaderCommand.Execute(option);
        }
    }

    /// <summary>房间名后的三点按钮：展开房间菜单。</summary>
    private void OpenRoomMenu_Click(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.FrameworkElement { ContextMenu: { } menu } element)
        {
            menu.PlacementTarget = element;
            menu.Placement = System.Windows.Controls.Primitives.PlacementMode.Bottom;
            menu.IsOpen = true;
        }
    }

    /// <summary>房间菜单：解散房间。</summary>
    private void DissolveGuild_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
        {
            vm.DissolveGuildCommand.Execute(null);
        }
    }

    private void Minimize_Click(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;

    private void Close_Click(object sender, RoutedEventArgs e) => Close();

    protected override void OnClosing(CancelEventArgs e)
    {
        if (!_exiting && DataContext is MainViewModel vm && vm.CloseToTray)
        {
            e.Cancel = true;
            HideToTray();
            return;
        }
        base.OnClosing(e);
    }

    protected override void OnClosed(EventArgs e)
    {
        Cleanup();
        base.OnClosed(e);
        // 主窗口真正关闭时结束进程，避免后台残留
        Application.Current.Shutdown();
    }
}
