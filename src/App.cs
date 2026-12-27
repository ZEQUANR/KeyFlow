using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace KeyFlow {
    internal static class Program {
        [STAThread] static void Main() {
            bool first;
            using (var instance=new Mutex(true,@"Local\KeyFlow.Macro.Editor.1",out first)) {
                if (!first) { MessageBox.Show("键序正在运行，请从任务栏打开。","键序");return; }
                try {
                    var app=new Application { ShutdownMode=ShutdownMode.OnMainWindowClose };
                    string path=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"KeyFlow","macros.xml");
                    var editor=new Editor(path);
                    app.MainWindow=editor.Win;
                    editor.Connect();
                    app.Run(editor.Win);
                } catch (Exception ex) { MessageBox.Show(ex.GetBaseException().Message,"键序未能运行"); }
            }
        }
    }

    internal partial class Editor {
        IntPtr hwnd;
        Hooks hooks;
        Window banner;
        TextBlock counter;
        Player player;
        Thread thread;
        bool closing, closeAfterRelease, consent, hold, waiting, registeredRun, registeredRecord;
        DateTime deadline;
        readonly DispatcherTimer tick=new DispatcherTimer { Interval=TimeSpan.FromMilliseconds(80) };
        readonly int[] controls={119,120};
        public void Connect() {
            Win.SourceInitialized+=delegate {
                hwnd=new WindowInteropHelper(Win).Handle;
                HwndSource.FromHwnd(hwnd).AddHook(Hotkey);
                var failed=controls.Where(k=>!Native.RegisterHotKey(hwnd,k,0x4000,k)).ToArray();
                registeredRecord=!failed.Contains(119);
                registeredRun=!failed.Contains(120);
                if (failed.Length>0) Win.Loaded+=delegate {
                    Modal(()=>MessageBox.Show(Win,"无法注册 "+String.Join("、",failed.Select(Keys.Name))+"，请关闭占用快捷键的程序后重新打开键序。也可以用窗口按钮启动。","快捷键冲突"));
                };
            };
            Click("Record",Record);
            Click("Run",delegate { if (busy) Stop(); else Start(true); });
            tick.Tick+=delegate {
                if (Native.IsDown(123) || (hold && !Native.IsDown(120))) { Stop();return; }
                if (waiting) {
                    int remaining=(int)Math.Ceiling((deadline-DateTime.UtcNow).TotalSeconds);
                    if (remaining<=0) Play();
                    else Status(remaining+" 秒后运行，请切换到目标窗口。按 F12 取消");
                } else if (banner!=null && hooks!=null) {
                    counter.Text="录制中   "+hooks.Time.Elapsed.ToString(@"mm\:ss")+"    "+hooks.Capture.Steps.Count+" 个动作";
                } else if (player!=null) {
                    Status((player.Locked ? "末键保持中" : "正在执行")+"    第 "+player.Round+" 轮    动作 "+(player.Index+1)+" / "+rows.Count+"    F12 停止");
                }
            };
            Win.Closing+=(sender,e)=> {
                // SendInput can call back into the UI hook. Keep pumping messages
                // until the worker has released its keys, then finish closing.
                if (player!=null) {
                    closeAfterRelease=true;
                    e.Cancel=true;
                    player.Stop();
                    return;
                }
                closing=true;tick.Stop();
                if (hooks!=null) hooks.Dispose();
                if (banner!=null) banner.Close();
                foreach (int k in controls) Native.UnregisterHotKey(hwnd,k);
                if (saveTimer.IsEnabled) Save();
            };
        }
        IntPtr Hotkey(IntPtr h,int msg,IntPtr w,IntPtr l,ref bool handled) {
            if (msg==0x312 && !modal && !closing) {
                handled=true;
                int k=w.ToInt32();
                if (busy) {
                    if (k==123 || (k==120 && banner==null)) Stop();
                    else if (k==119 && banner!=null) EndRecording(true);
                }
                else if (k==119) Record();
                else if (k==120) Start(false);
            }
            return IntPtr.Zero;
        }
        void Listen(IntPtr overlay) {
            Hooks active=null;
            active=new Hooks(overlay,Lib.Motion,delegate(int k) {
                if (hooks!=active || closing) return;
                if (k==123) Stop();
                else if (banner!=null && (k==119 || k==118)) EndRecording(true);
                else if (banner==null && (k==120 || (k==-120 && hold))) Stop();
            });
            active.RegisteredRun=registeredRun;
            active.RegisteredRecord=registeredRecord;
            active.Start();
            hooks=active;
        }
        void SetBusy(bool value) {
            busy=value;
            foreach (var id in new[]{"Sidebar","Tools","Settings","Record","MacroTools","Help"}) Get<UIElement>(id).IsEnabled=!busy;
            steps.IsHitTestVisible=!busy;
            steps.Focusable=!busy;
            Txt("RunIcon").Text=value ? "\uE71A" : "\uE768";
            Txt("RunTitle").Text=value ? "停止" : "运行";
            Txt("RunKey").Text=value ? "F12" : "F9";
            Btn("Run").Background=value ? ColorOf("#BC334A") : (Brush)Win.Resources["Blue"];
            if (value) tick.Start();
            else {
                tick.Stop();
                if (hooks!=null) hooks.Dispose();
                hooks=null;waiting=false;hold=false;
            }
        }
        void Start(bool button) {
            if (busy || modal) return;
            foreach (var commit in commits.Values) commit();
            if (plan.Error!=null) { Status(plan.Error,true);System.Media.SystemSounds.Beep.Play();return; }
            hold=!button && Current.HoldTrigger;
            try {
                Listen(IntPtr.Zero);
                if (hold && !Native.IsDown(120)) { SetBusy(false);Status("按住 F9 即可执行");return; }
                SetBusy(true);
                if (button) {
                    waiting=true;
                    deadline=DateTime.UtcNow.AddSeconds(3);
                    Status("3 秒后运行，请切换到目标窗口。按 F12 取消");
                } else Play();
            } catch (Exception ex) { SetBusy(false);Status(ex.Message,true); }
        }
        void Play() {
            waiting=false;
            IntPtr target=Native.GetForegroundWindow();
            if (target==IntPtr.Zero || target==hwnd) {
                SetBusy(false);Status("未选择目标。请切换到其他窗口后按 F9",true);return;
            }
            var task=new Player(Native.Emit,()=>Native.GetForegroundWindow()==target);
            player=task;
            var currentPlan=plan;
            thread=new Thread(new ThreadStart(delegate {
                string status=task.Run(currentPlan);
                Win.Dispatcher.BeginInvoke(new Action(delegate {
                    if (closing) return;
                    player=null;thread=null;SetBusy(false);Status(status,status!="已停止" && status!="执行完成");
                    if (closeAfterRelease) Win.Close();
                }));
            })) { IsBackground=true,Name="KeyFlow Playback" };
            thread.Start();
        }
        void Stop() {
            if (banner!=null) EndRecording(false);
            else if (waiting) { SetBusy(false); Status("已取消运行"); }
            else if (player!=null) player.Stop();
        }
        void Record() {
            if (busy || modal) return;
            if (!consent) {
                Modal(delegate {
                    consent=MessageBox.Show(Win,"开始后会在各窗口记录键盘和鼠标操作。请勿输入密码或其他隐私内容。\n\nF8 结束并预览，F12 直接丢弃。确认保留后才会保存到本机。\n\n现在开始录制吗？","开始录制",MessageBoxButton.OKCancel,MessageBoxImage.Information)==MessageBoxResult.OK;
                });
                if (!consent) return;
            }
            var row=new DockPanel { Margin=new Thickness(12,6,7,6) };
            var end=new Button { Content="结束  F8",Width=77,Height=30 };
            end.Click+=delegate { EndRecording(true); };
            DockPanel.SetDock(end,Dock.Right);row.Children.Add(end);
            var drop=new Button { Content="丢弃",Width=54,Height=30,Margin=new Thickness(0,0,6,0) };
            drop.Click+=delegate { EndRecording(false); };
            DockPanel.SetDock(drop,Dock.Right);row.Children.Add(drop);
            counter=new TextBlock { Foreground=Brushes.White,FontWeight=FontWeights.Bold,VerticalAlignment=VerticalAlignment.Center };
            row.Children.Add(counter);
            banner=new Window { WindowStyle=WindowStyle.None,ResizeMode=ResizeMode.NoResize,Background=ColorOf("#B32843"),
                ShowActivated=false,ShowInTaskbar=false,Topmost=true,Title="录制中 · 键序",Content=row,Width=365,Height=43,
                Left=SystemParameters.WorkArea.Left+(SystemParameters.WorkArea.Width-365)/2,Top=SystemParameters.WorkArea.Top+6,
                FontFamily=Win.FontFamily,FontSize=13 };
            banner.Resources.MergedDictionaries.Add(Win.Resources);
            banner.Closing+=(o,e)=>{ if (banner==o && !closing) { e.Cancel=true;Win.Dispatcher.BeginInvoke(new Action(()=>EndRecording(false))); } };
            try {
                Win.WindowState=WindowState.Minimized;
                banner.Show();
                Listen(new WindowInteropHelper(banner).Handle);
                SetBusy(true);
                Status("正在录制    F8 结束，F12 丢弃");
            } catch(Exception ex) {
                EndRecording(false);Status("录制未启动，"+ex.Message,true);
            }
        }
        void EndRecording(bool keep) {
            if (banner==null) return;
            Window bar=banner;
            banner=null;
            var active=hooks;
            SetBusy(false);
            bar.Close(); Win.WindowState=WindowState.Normal;Win.Activate();
            if (!keep || active==null) { Status("已丢弃本次录制");return; }
            var capture=active.Capture;
            capture.Finish(active.Time.ElapsedMilliseconds);
            if (capture.Steps.Count==0) { Status("没有录到动作");return; }
            Modal(delegate {
                var dialog=new Dialog(Win,"录制完成","保留为新宏");
                dialog.Note("共 "+capture.Steps.Count+" 个动作，用时 "+active.Time.Elapsed.TotalSeconds.ToString("0.0")+" 秒。"+(capture.Steps.Count>=19500 ? "已达到录制上限。" : "")+"\n"+
                    String.Join("   →   ",capture.Steps.Take(8).Select(s=>s.Label))+(capture.Steps.Count>8 ? " …" : "")+"\n\n确认保留后会自动保存到本机，取消将丢弃。");
                if (dialog.Show(()=>null)) AddMacro(new Macro { Name="录制 "+DateTime.Now.ToString("MM-dd HH.mm.ss"),Steps=capture.Steps });
                else Status("已丢弃本次录制");
            });
        }
    }
}
