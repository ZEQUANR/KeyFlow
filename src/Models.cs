using System;
using System.IO;
using System.Collections.Generic;
using System.Linq;
using System.Windows.Input;
using System.Xml;
using System.Xml.Serialization;

namespace KeyFlow {
    public enum ActionType { Tap, Down, Up, Move, Wheel, Horizontal }
    public enum Mode { Once, Loop, Rapid }

    public class Step {
        public ActionType Kind;
        public int Code = 65, Wait, Hold = 60, X, Y, Delta = 120;
        public bool At, Extended;
        public Step Copy() { return (Step)MemberwiseClone(); }
        public bool Press { get { return Kind == ActionType.Tap || Kind == ActionType.Down; } }
        public bool Button { get { return Kind <= ActionType.Up; } }
        public bool Mouse { get { return !Button || Keys.Mouse(Code); } }
        public bool Position { get { return Mouse && (At || Kind == ActionType.Move); } }
        public string Label { get {
            if (Button) return Keys.Name(Code);
            if (Kind == ActionType.Move) return "移动";
            return (Kind == ActionType.Horizontal ? (Delta > 0 ? "右滚" : "左滚") : (Delta > 0 ? "上滚" : "下滚")) + " " + Math.Abs((long)Delta);
        }}
        public string Verb { get {
            if (!Button) return Kind == ActionType.Move ? "鼠标移动" : "滚轮";
            return Kind == ActionType.Tap ? (Mouse ? "点击" : "敲击") : Kind == ActionType.Down ? "按下" : "松开";
        }}
        public string Coord { get { return Position ? X + ", " + Y : ""; } }
        public string Glyph { get { return Mouse ? "\uE962" : "\uE765"; } }
        public string DelayText { get { return Wait + " ms"; } }
        [XmlIgnore] public int Number { get; set; }
        [XmlIgnore] public string Duration { get; set; }
        [XmlIgnore] public string Tint { get; set; }
        public static Step Tap(int key, int time, int pause) { return new Step { Code = key, Hold = time, Wait = pause }; }
    }

    public static class Keys {
        public static bool Mouse(int k) { return k == 1 || k == 2 || k == 4 || k == 5 || k == 6; }
        public static bool Reserved(int k) { return k == 119 || k == 120 || k == 123; }
        public static bool Valid(int k) { return k > 0 && k < 255 && !Reserved(k); }
        public static bool Extended(int k) {
            return k == 163 || k == 165 || k == 111 || k == 144 || (k >= 33 && k <= 46) || (k >= 91 && k <= 93);
        }
        public static string Name(int k) {
            switch (k) {
                case 1: return "鼠标左键"; case 2: return "鼠标右键"; case 4: return "鼠标中键";
                case 5: return "侧键 1"; case 6: return "侧键 2"; case 13: return "Enter";
                case 160: return "左 Shift"; case 161: return "右 Shift"; case 162: return "左 Ctrl";
                case 163: return "右 Ctrl"; case 164: return "左 Alt"; case 165: return "右 Alt";
                case 27: return "Esc"; case 8: return "Backspace"; case 20: return "Caps Lock";
            }
            if (k >= 48 && k <= 57) return ((char)k).ToString();
            Key key = KeyInterop.KeyFromVirtualKey(k);
            return key == Key.None ? "VK " + k : key.ToString();
        }
    }

    public class Macro {
        public string Name { get; set; }
        public Macro() { Name="新建宏"; }
        public List<Step> Steps = new List<Step>();
        public Mode Mode;
        public int Gap = 100, Count = 0, ChargeTime = 800, RapidKey = 1, RapidTime = 30;
        public bool Charge, Latch, HoldTrigger;
        public bool Charged { get { return Mode != Mode.Rapid && Charge; } }
        public bool UntilStop { get { return Charged && Latch; } }
        public string Icon { get { return Mode == Mode.Rapid ? "\uE945" : Mode == Mode.Loop ? "\uE8EE" : "\uE765"; } }
        public string Info { get {
            if (Mode == Mode.Rapid) return Keys.Name(RapidKey) + " · 连发";
            return Steps.Count + " 个动作 · " + (Mode == Mode.Once ? "单次" : "循环");
        }}
        public List<Step> ActiveSteps() {
            return Mode == Mode.Rapid ? new List<Step> { Step.Tap(RapidKey, RapidTime, 0) } : Steps;
        }
        public override string ToString() { return Name; }
        public void Check() {
            if (String.IsNullOrWhiteSpace(Name) || Steps == null || Steps.Count > 20000 ||
                Gap < 0 || Gap > 600000 || Count < 0 || Count > 99999 || ChargeTime < 1 ||
                ChargeTime > 600000 || !Keys.Valid(RapidKey) || RapidTime < 1 || RapidTime > 600000)
                throw new InvalidDataException("宏参数超出范围");
            foreach (Step s in Steps) {
                if (s == null || (s.Button && !Keys.Valid(s.Code)) || s.Wait < 0 || s.Wait > 600000 ||
                    (s.Kind == ActionType.Tap && (s.Hold < 1 || s.Hold > 600000)))
                    throw new InvalidDataException("动作参数超出范围");
            }
        }
    }

    public class Library {
        public List<Macro> Items = new List<Macro>();
        public int Index;
        public bool Motion;
        public static Library Examples() {
            var lib = new Library();
            lib.Items.Add(new Macro { Name = "三键蓄力", Charge = true, Steps = new List<Step> {
                Step.Tap(81,80,0), Step.Tap(87,80,100), Step.Tap(69,60,140) } });
            lib.Items.Add(new Macro { Name = "左键连发", Mode = Mode.Rapid, Gap = 70 });
            lib.Items.Add(new Macro { Name = "双键循环", Mode = Mode.Loop, Count = 5, Gap = 300,
                Steps = new List<Step> { Step.Tap(65,100,0), Step.Tap(68,100,150) } });
            return lib;
        }
        public static Library Load(string file) {
            using (var reader = XmlReader.Create(file, new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit, MaxCharactersInDocument = 32000000 })) {
                var result = (Library)new XmlSerializer(typeof(Library)).Deserialize(reader);
                if (result.Items.Count == 0) throw new InvalidDataException();
                foreach (Macro m in result.Items) m.Check();
                if (result.Index < 0 || result.Index >= result.Items.Count) result.Index = 0;
                return result;
            }
        }
        public void Save(string file) {
            Directory.CreateDirectory(Path.GetDirectoryName(file));
            string temp = file + ".tmp";
            using (var stream = File.Create(temp)) {
                new XmlSerializer(typeof(Library)).Serialize(stream, this);
                if (stream.Length > 32000000) throw new IOException("宏库已满，请删除不用的录制");
            }
            if (File.Exists(file)) File.Replace(temp,file,null);
            else File.Move(temp,file);
        }
    }

    public class Stroke {
        public long Time;
        public int Index;
        public Step Step;
        public ActionType Kind;
        public bool Position;
    }
    public class Span {
        public int Index;
        public long Start, End;
        public Step Step;
    }

    public class Plan {
        public List<Stroke> Events = new List<Stroke>();
        public List<Span> Bars = new List<Span>();
        public long Length;
        public int Last, Rounds, Gap;
        public bool Latch;
        public string Error;
        public static Plan Build(Macro m) {
            var p = new Plan { Gap = m.Gap, Rounds = m.Mode == Mode.Once ? 1 : m.Count, Latch = m.UntilStop };
            var steps = m.ActiveSteps();
            p.Last = m.Charged ? steps.FindLastIndex(s => s.Press) : -1;
            if (steps.Count == 0) p.Error = "请先添加动作或录制键鼠操作";
            else if (m.Charged && p.Last < 0) p.Error = "蓄力需要一个按键或鼠标按下动作";
            else if (p.Latch && p.Rounds != 1) p.Error = "保持到停止仅适用于单次执行，请改用定时蓄力";
            var held = new Dictionary<int,Span>();
            long t = 0;
            for (int i = 0; i < steps.Count; ++i) {
                Step s = steps[i];
                t += s.Wait;
                bool charge = i == p.Last;
                var e = new Stroke { Time = t, Index = i, Kind = s.Kind == ActionType.Tap ? ActionType.Down : s.Kind, Step = s, Position = s.Position };
                if (s.Kind == ActionType.Up) {
                    Span b;
                    if (!held.TryGetValue(s.Code,out b)) {
                        p.Error = "第 " + (i+1) + " 步缺少对应的按下动作";
                        continue;
                    }
                    held.Remove(s.Code);
                    if (b.Index == p.Last) {
                        if (s.Position) p.Events.Add(new Stroke { Time=t, Index=i, Kind=ActionType.Move, Step=s, Position=true });
                        if (p.Latch) continue;
                        e.Time = b.Start + m.ChargeTime;
                        e.Position = false;
                    }
                    b.End = e.Time;
                }
                p.Events.Add(e);
                if (!s.Press) continue;
                var bar = new Span { Index=i, Start=t, End=t, Step=s };
                p.Bars.Add(bar);
                if (held.ContainsKey(s.Code)) p.Error = "第 " + (i+1) + " 步重复按下了 " + s.Label;
                if (s.Kind == ActionType.Down) held[s.Code] = bar;
                else if (!charge || !p.Latch) {
                    t += charge ? m.ChargeTime : s.Hold;
                    bar.End = t;
                    p.Events.Add(new Stroke { Time=t, Index=i, Step=s, Kind=ActionType.Up });
                }
            }
            foreach (var b in held.Values) {
                if (b.Index != p.Last) { p.Error = "请为 " + b.Step.Label + " 添加松开动作，或改为敲击"; continue; }
                if (!p.Latch) {
                    b.End = b.Start + m.ChargeTime;
                    p.Events.Add(new Stroke { Time=b.End, Index=b.Index, Step=b.Step, Kind=ActionType.Up });
                }
            }
            p.Events = p.Events.OrderBy(e=>e.Time).ToList();
            p.Length = p.Events.Count == 0 ? 0 : p.Events.Last().Time;
            if (p.Latch && p.Last >= 0) p.Bars.Last().End = Math.Max(p.Length,p.Bars.Last().Start+500);
            return p;
        }
    }
}
