using System;
using System.Runtime.InteropServices;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Threading;
using System.Windows.Threading;

namespace KeyFlow {
    internal static class Native {
        internal delegate IntPtr Hook(int n, IntPtr w, IntPtr l);
        [DllImport("user32.dll",SetLastError=true)] internal static extern IntPtr SetWindowsHookEx(int type,Hook cb,IntPtr mod,uint thread);
        [DllImport("user32.dll")] internal static extern bool UnhookWindowsHookEx(IntPtr handle);
        [DllImport("user32.dll")] internal static extern IntPtr CallNextHookEx(IntPtr h,int code,IntPtr w,IntPtr l);
        [DllImport("kernel32.dll")] internal static extern IntPtr GetModuleHandle(string name);
        [DllImport("user32.dll")] internal static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] internal static extern bool RegisterHotKey(IntPtr hwnd,int id,uint flags,int key);
        [DllImport("user32.dll")] internal static extern bool UnregisterHotKey(IntPtr hwnd,int id);
        [DllImport("user32.dll")] internal static extern short GetAsyncKeyState(int key);
        internal static bool IsDown(int k) { return GetAsyncKeyState(k)<0; }
        [DllImport("user32.dll")] internal static extern int GetSystemMetrics(int index);
        [DllImport("user32.dll")] internal static extern IntPtr WindowFromPoint(Point point);
        [DllImport("user32.dll")] internal static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
        [DllImport("user32.dll",SetLastError=true)] static extern uint SendInput(uint n, ref Input data,int size);
        [DllImport("winmm.dll")] internal static extern uint timeBeginPeriod(uint ms);
        [DllImport("winmm.dll")] internal static extern uint timeEndPeriod(uint ms);
        [StructLayout(LayoutKind.Sequential)] internal struct Point { public int x,y; }
        [StructLayout(LayoutKind.Sequential)] internal struct MouseData { public Point point; public uint data,flags,time; public UIntPtr extra; }
        [StructLayout(LayoutKind.Sequential)] internal struct KeyData { public int code,scan,flags,time; public UIntPtr extra; }
        [StructLayout(LayoutKind.Sequential)] internal struct MouseInput { public int x,y,data; public uint flags,time; public UIntPtr extra; }
        [StructLayout(LayoutKind.Sequential)] internal struct KeyInput { public ushort key,scan; public uint flags,time; public UIntPtr extra; }
        [StructLayout(LayoutKind.Explicit)] internal struct Union { [FieldOffset(0)] public KeyInput key; [FieldOffset(0)] public MouseInput mouse; }
        [StructLayout(LayoutKind.Sequential)] internal struct Input { public uint type; public Union value; }
        static readonly int Size = Marshal.SizeOf(typeof(Input));
        static void Send(Input input) {
            if (SendInput(1,ref input,Size) != 1) throw new InvalidOperationException("系统拒绝输入，请检查目标窗口权限");
        }
        internal static int Normalize(int pixel,int origin,int width) {
            if (pixel < origin || (long)pixel >= (long)origin+width) throw new InvalidOperationException("录制坐标超出当前桌面，已停止");
            return Math.Min(65535,(int)(((long)(pixel-origin)*65536+32768)/width));
        }
        internal static Input Button(Step s, bool up) {
            Input input = new Input();
            if (Keys.Mouse(s.Code)) {
                uint flag = s.Code == 1 ? 2u : s.Code == 2 ? 8u : s.Code == 4 ? 32u : 128u;
                input.value.mouse.flags = up ? flag*2 : flag;
                if (s.Code >= 5) input.value.mouse.data = s.Code-4;
            } else {
                input.type=1;
                input.value.key.key = (ushort)s.Code;
                input.value.key.flags = (up ? 2u : 0u) | (s.Extended ? 1u : 0u);
            }
            return input;
        }
        internal static void Emit(Stroke e) {
            Step s=e.Step;
            if (e.Position) {
                var move = new Input();
                move.value.mouse.x = Normalize(s.X,GetSystemMetrics(76),GetSystemMetrics(78));
                move.value.mouse.y = Normalize(s.Y,GetSystemMetrics(77),GetSystemMetrics(79));
                move.value.mouse.flags = 0xC001;
                Send(move);
            }
            if (e.Kind == ActionType.Move) return;
            if (e.Kind == ActionType.Wheel || e.Kind == ActionType.Horizontal) {
                var wheel = new Input();
                wheel.value.mouse.data=s.Delta;
                wheel.value.mouse.flags = e.Kind == ActionType.Wheel ? 2048u : 4096u;
                Send(wheel);
            } else Send(Button(s,e.Kind==ActionType.Up));
        }
    }

    internal sealed class Player {
        readonly ManualResetEventSlim stop = new ManualResetEventSlim(false);
        readonly List<Step> pressed = new List<Step>();
        readonly Action<Stroke> emit;
        readonly Func<bool> focused;
        readonly Stopwatch clock = new Stopwatch();
        public volatile int Round, Index = -1;
        public volatile bool Locked;
        public Player(Action<Stroke> emit,Func<bool> focused) { this.emit=emit; this.focused=focused; }
        public void Stop() { stop.Set(); }
        bool WaitUntil(long ms) {
            while (!stop.IsSet) {
                if (!focused()) throw new InvalidOperationException("目标窗口已切换，回放已停止");
                long left=ms-clock.ElapsedMilliseconds;
                if (left <= 0) return true;
                stop.Wait((int)Math.Min(20,left));
            }
            return false;
        }
        public string Run(Plan p) {
            if (p.Error != null) return p.Error;
            bool timer = Native.timeBeginPeriod(1)==0;
            string result=null;
            try {
                for (Round=1; p.Rounds==0 || Round<=p.Rounds; Round++) {
                    clock.Restart();
                    foreach (var e in p.Events) {
                        if (!WaitUntil(e.Time)) break;
                        Index=e.Index;
                        emit(e);
                        if (e.Kind == ActionType.Down) pressed.Add(e.Step);
                        if (e.Kind == ActionType.Up) pressed.RemoveAll(s => s.Code==e.Step.Code);
                    }
                    if (stop.IsSet) break;
                    if (p.Latch) { Locked=true; WaitUntil(long.MaxValue); break; }
                    if (Round == p.Rounds) break;
                    if (!WaitUntil(clock.ElapsedMilliseconds+Math.Max(p.Gap,10-p.Length))) break;
                }
                result=stop.IsSet ? "已停止" : "执行完成";
            } catch (Exception ex) { result=ex.Message; }
            finally {
                for (int i=pressed.Count-1;i>=0;--i) {
                    try { emit(new Stroke { Step=pressed[i], Kind=ActionType.Up }); }
                    catch { result="系统未接受松开指令，请手动按下并松开相关键"; }
                }
                if (timer) Native.timeEndPeriod(1);
            }
            return result;
        }
    }

    // Collapse a simple press/release into one editable tap. Overlapping presses
    // stay separate so chords and mouse drags keep their original event order.
    internal class Capture {
        public List<Step> Steps = new List<Step>();
        readonly List<Step> held = new List<Step>();
        long last, lastMove = -100;
        public bool Motion;
        public bool Dragging { get { return held.Exists(s=>s.Mouse); } }
        public void Add(Step s,long now) {
            if (s.Button && (!Keys.Valid(s.Code) || (s.Kind==ActionType.Down)==held.Exists(a=>a.Code==s.Code))) return;
            if (s.Kind==ActionType.Move) {
                if ((!Motion && !Dragging) || now-lastMove<16) return;
                lastMove=now;
            }
            s.Wait=Steps.Count==0 ? 0 : (int)Math.Min(600000,now-last);
            last=now;
            if (s.Kind==ActionType.Down) held.Add(s);
            if (s.Kind==ActionType.Up) {
                held.RemoveAll(a=>a.Code==s.Code);
                var prev=Steps[Steps.Count-1];
                if (prev.Kind==ActionType.Down && prev.Code==s.Code && (!s.Mouse || (prev.X==s.X && prev.Y==s.Y))) {
                    prev.Kind=ActionType.Tap;
                    prev.Hold=Math.Max(1,s.Wait);
                    return;
                }
            }
            Steps.Add(s);
        }
        public void Finish(long now) {
            while (held.Count>0) {
                Step up=held[held.Count-1].Copy();
                up.Kind=ActionType.Up;
                up.At=false;
                Add(up,now);
            }
        }
    }

    internal sealed class Hooks : IDisposable {
        readonly Native.Hook key, mouse;
        readonly Action<int> control;
        readonly Dispatcher ui = Dispatcher.CurrentDispatcher;
        readonly IntPtr banner;
        IntPtr kh,mh;
        public Capture Capture;
        public Stopwatch Time = new Stopwatch();
        bool full;
        public Hooks(IntPtr banner,bool motion,Action<int> control) {
            this.control=control;
            this.banner=banner;
            key=KeyEvent;
            mouse=MouseEvent;
            if (banner!=IntPtr.Zero) Capture=new Capture { Motion=motion };
        }
        public bool RegisteredRecord, RegisteredRun;
        bool runKeyHeld;
        public void Start() {
            IntPtr module=Native.GetModuleHandle(null);
            kh=Native.SetWindowsHookEx(13,key,module,0);
            if (kh!=IntPtr.Zero && Capture!=null) mh=Native.SetWindowsHookEx(14,mouse,module,0);
            if (kh==IntPtr.Zero || (Capture!=null && mh==IntPtr.Zero)) {
                var error=new Win32Exception();
                Dispose();
                throw error;
            }
            Time.Start();
            runKeyHeld=Native.IsDown(120);
        }
        void Push(Step s) {
            if (full) return;
            Capture.Add(s,Time.ElapsedMilliseconds);
            if (Capture.Steps.Count>=19500) {
                full=true;
                ui.BeginInvoke(control,118);
            }
        }
        IntPtr KeyEvent(int n,IntPtr w,IntPtr l) {
            if (n>=0) {
                var k=(Native.KeyData)Marshal.PtrToStructure(l,typeof(Native.KeyData));
                bool up=(k.flags&128)!=0;
                if ((k.flags&16)==0) {
                    if (Keys.Reserved(k.code)) {
                        if (k.code==120) {
                            bool repeated=runKeyHeld && !up;
                            runKeyHeld=!up;
                            if (repeated) return new IntPtr(1);
                        }
                        // Let Windows apply MOD_NOREPEAT for plain hotkeys, including
                        // the key that started this session. Handle modified stops here.
                        if (!up && ((k.code==119 && RegisteredRecord) || (k.code==120 && RegisteredRun))
                            && !Native.IsDown(16) && !Native.IsDown(17) && !Native.IsDown(18)
                            && !Native.IsDown(91) && !Native.IsDown(92))
                            return Native.CallNextHookEx(kh,n,w,l);
                        if ((!up && (k.code==123 || (k.code==119 && Capture!=null) || (k.code==120 && Capture==null))) ||
                            (up && k.code==120 && Capture==null)) ui.BeginInvoke(control,up ? -120 : k.code);
                        // Key-up must reach Windows to clear the initiating hotkey.
                        if (!up) return new IntPtr(1);
                    } else if (Capture!=null) {
                        Push(new Step { Kind=up ? ActionType.Up : ActionType.Down,Code=k.code,Extended=(k.flags&1)!=0 });
                    }
                }
            }
            return Native.CallNextHookEx(kh,n,w,l);
        }
        IntPtr MouseEvent(int n,IntPtr w,IntPtr l) {
            if (n>=0) {
                var data=(Native.MouseData)Marshal.PtrToStructure(l,typeof(Native.MouseData));
                int msg=w.ToInt32();
                if ((data.flags&1)==0 && (msg!=512 || Capture.Motion || Capture.Dragging) &&
                    Native.GetAncestor(Native.WindowFromPoint(data.point),2)!=banner) {
                    var s=new Step { At=true,X=data.point.x,Y=data.point.y };
                    if (msg==512) s.Kind=ActionType.Move;
                    else if (msg==522 || msg==526) {
                        s.Kind=msg==522 ? ActionType.Wheel : ActionType.Horizontal;
                        s.Delta=unchecked((short)(data.data>>16));
                    } else {
                        switch (msg) {
                            case 513: case 514: s.Code=1; break;
                            case 516: case 517: s.Code=2; break;
                            case 519: case 520: s.Code=4; break;
                            case 523: case 524: s.Code=4+(int)(data.data>>16); break;
                            default: return Native.CallNextHookEx(mh,n,w,l);
                        }
                        s.Kind=msg==514 || msg==517 || msg==520 || msg==524 ? ActionType.Up : ActionType.Down;
                    }
                    Push(s);
                }
            }
            return Native.CallNextHookEx(mh,n,w,l);
        }
        public void Dispose() {
            if (kh!=IntPtr.Zero) Native.UnhookWindowsHookEx(kh);
            if (mh!=IntPtr.Zero) Native.UnhookWindowsHookEx(mh);
            kh=mh=IntPtr.Zero;
            Time.Stop();
        }
    }
}
