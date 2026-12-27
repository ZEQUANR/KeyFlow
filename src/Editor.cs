using System;
using System.IO;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Markup;
using System.Windows.Threading;
using System.Reflection;
using Path=System.IO.Path;

namespace KeyFlow {
    internal partial class Editor {
        public Window Win;
        T Get<T>(string id) where T:class { return (T)Win.FindName(id); }
        Button Btn(string id) { return Get<Button>(id); }
        TextBlock Txt(string id) { return Get<TextBlock>(id); }
        void Click(string id,Action act) { Btn(id).Click+=delegate { act(); }; }
        void Visible(string id,bool show) { Get<UIElement>(id).Visibility=show ? Visibility.Visible : Visibility.Collapsed; }
        static Brush ColorOf(string hex) { return (Brush)new BrushConverter().ConvertFromString(hex); }
        public Library Lib;
        string file;
        Macro Current { get { return Lib.Items[Lib.Index]; } }
        ListBox macros,steps;
        List<Step> rows;
        Canvas chart;
        Plan plan;
        bool updating, busy, modal;
        readonly DispatcherTimer saveTimer=new DispatcherTimer { Interval=TimeSpan.FromMilliseconds(450) };
        readonly Dictionary<string,Action> commits = new Dictionary<string,Action>();
        public Editor(string path) {
            file=path;
            using (Stream stream=Assembly.GetExecutingAssembly().GetManifestResourceStream("Shell.xaml")) Win=(Window)XamlReader.Load(stream);
            macros=Get<ListBox>("Macros"); steps=Get<ListBox>("Steps"); chart=Get<Canvas>("Chart");
            try { Lib=File.Exists(path) ? Library.Load(path) : Library.Examples(); }
            catch {
                Lib=Library.Examples();
                file=path+".recovered";
                if (File.Exists(file)) file=path+"."+DateTime.Now.Ticks;
                MessageBox.Show("宏库读取失败，原文件已保留。本次将保存至\n"+file,"键序");
            }
            Click("Close",()=>Win.Close());
            Click("Minimize",()=>Win.WindowState=WindowState.Minimized);
            Click("Maximize",()=>Win.WindowState=Win.WindowState==WindowState.Maximized ? WindowState.Normal : WindowState.Maximized);
            Win.StateChanged+=delegate {
                bool max=Win.WindowState==WindowState.Maximized;
                Get<Border>("Frame").Margin=new Thickness(max ? 7 : 0);
                Btn("Maximize").Content=max ? "\uE923" : "\uE922";
            };
            Click("Help",()=>Modal(delegate {
                MessageBox.Show(Win,"F8  开始或结束录制，结束后可保留为新宏。\nF9  在目标窗口执行当前宏，按住模式松开即停。\nF12  停止运行或丢弃本次录制。\n\n双击动作可编辑按键、等待与时长。组合键可用多条按下、松开动作组成。末键蓄力会覆盖最后一次按下的时长。\n\n循环重复整组动作，连发只重复指定按键。次数填 0 可无限重复。切换目标窗口会停止执行。\n\n录制期间请勿输入密码。确认保留的录制与设置以明文保存在本机。\n"+file,"使用说明");
            }));
            Click("New",()=>NameMacro(false));
            Click("Rename",()=>NameMacro(true));
            Click("Copy",delegate {
                Macro copy=new Macro { Name=Current.Name+" 副本",Mode=Current.Mode,Charge=Current.Charge,
                    ChargeTime=Current.ChargeTime,Latch=Current.Latch,Count=Current.Count,Gap=Current.Gap,HoldTrigger=Current.HoldTrigger,
                    RapidTime=Current.RapidTime,RapidKey=Current.RapidKey,Steps=Current.Steps.Select(s=>s.Copy()).ToList() };
                AddMacro(copy);
            });
            Click("Remove",()=>Modal(delegate {
                if (MessageBox.Show(Win,"删除“"+Current.Name+"”及其所有动作？","删除宏",MessageBoxButton.YesNo,MessageBoxImage.Question,MessageBoxResult.No)!=MessageBoxResult.Yes) return;
                Lib.Items.RemoveAt(Lib.Index);
                if (Lib.Items.Count==0) Lib.Items.Add(new Macro());
                Lib.Index=Math.Min(Lib.Index,Lib.Items.Count-1);
                Refresh(true);
            }));
            Click("Add",()=>EditStep(true)); Click("Edit",()=>EditStep(false)); Click("BurstKey",()=>EditStep(false));
            Click("Up",()=>Move(-1)); Click("Down",()=>Move(1)); Click("Delete",Delete);
            steps.MouseDoubleClick+=(o,e)=>{ if (!busy && ItemsControl.ContainerFromElement(steps,e.OriginalSource as DependencyObject)!=null) EditStep(false); };
            steps.KeyDown+=(o,e)=>{ if (e.Key==Key.Delete) Delete(); if (e.Key==Key.Enter) { e.Handled=true;EditStep(false); } };
            macros.SelectionChanged+=delegate {
                if (updating || macros.SelectedIndex<0) return;
                Lib.Index=macros.SelectedIndex;Refresh(true);
            };
            steps.SelectionChanged+=delegate { if (!updating) { Selection(); Draw(); } };
            chart.SizeChanged+=delegate { Draw(); };
            foreach (string id in new[]{"Once","Loop","Rapid","Timed","Latch","Toggle","Held"}) {
                Get<RadioButton>(id).Checked+=delegate {
                    if (updating) return;
                    if (id=="Once") Current.Mode=Mode.Once;
                    if (id=="Loop") { Current.Mode=Mode.Loop; Current.Latch=false; }
                    if (id=="Rapid") Current.Mode=Mode.Rapid;
                    if (id=="Timed" || id=="Latch") Current.Latch=id=="Latch";
                    if (id=="Toggle" || id=="Held") Current.HoldTrigger=id=="Held";
                    Refresh(true,steps.SelectedIndex);
                };
            }
            Get<CheckBox>("Charge").Click+=delegate { Current.Charge=Get<CheckBox>("Charge").IsChecked==true;Refresh(true,steps.SelectedIndex); };
            Get<CheckBox>("Motion").Click+=delegate { Lib.Motion=Get<CheckBox>("Motion").IsChecked==true;SaveLater(); };
            Number("ChargeTime",1,600000,()=>Current.ChargeTime,n=>Current.ChargeTime=n);
            Number("Count",0,99999,()=>Current.Count,n=>Current.Count=n);
            Number("RapidTime",1,600000,()=>Current.RapidTime,n=>Current.RapidTime=n);
            Number("Gap",0,600000,()=>Current.Gap,n=>Current.Gap=n);
            saveTimer.Tick+=delegate { Save(); };
            Refresh(false);
        }
        void Number(string id,int min,int max,Func<int> read,Action<int> set) {
            TextBox box=Get<TextBox>(id);
            box.MaxLength=6;
            box.ToolTip=min+" 至 "+max;
            commits[id]=delegate {
                if (updating || box.Text==read().ToString()) return;
                int n;
                if (!int.TryParse(box.Text,out n) || n<min || n>max) {
                    box.Text=read().ToString();
                    Status("请输入 "+min+" 至 "+max+" 的整数，已恢复原值",true);
                    return;
                }
                set(n); Refresh(true,steps.SelectedIndex);
            };
            box.LostKeyboardFocus+=delegate { commits[id](); };
            box.KeyDown+=(o,e)=>{ if (e.Key==Key.Enter) { commits[id]();box.SelectAll();e.Handled=true; } };
            box.GotKeyboardFocus+=delegate { box.SelectAll(); };
        }
        void Modal(Action act) { if (modal || busy) return; modal=true;try { act(); } finally { modal=false; } }
        void NameMacro(bool rename) {
            Modal(delegate {
                string name=new Dialog(Win,rename ? "重命名" : "新建宏","确定").AskName(rename ? Current.Name : "新建宏 "+(Lib.Items.Count+1));
                if (name==null) return;
                if (rename) { Current.Name=name;Refresh(true,steps.SelectedIndex); }
                else AddMacro(new Macro { Name=name });
            });
        }
        void AddMacro(Macro m) {
            Lib.Items.Add(m); Lib.Index=Lib.Items.Count-1;Refresh(true);macros.ScrollIntoView(m);
        }
        void EditStep(bool add) {
            Modal(delegate {
                bool rapid=Current.Mode==Mode.Rapid;
                int i=steps.SelectedIndex;
                if (!rapid && !add && i<0) return;
                if (add && !rapid && rows.Count>=20000) { Status("已达到 20000 个动作上限",true);return; }
                var s=rapid ? Step.Tap(Current.RapidKey,Current.RapidTime,0) : add ? Step.Tap(65,60,rows.Count==0 ? 0 : 100) : rows[i].Copy();
                if (!new Dialog(Win,rapid ? "设置连发键" : add ? "添加动作" : "编辑动作","确定").Edit(s,rapid)) return;
                if (rapid) Current.RapidKey=s.Code;
                else if (add) { i=rows.Count;rows.Add(s); }
                else rows[i]=s;
                Refresh(true,i);
            });
        }
        void Move(int d) {
            int i=steps.SelectedIndex;
            if (busy || Current.Mode==Mode.Rapid || i<0 || i+d<0 || i+d>=rows.Count) return;
            var s=rows[i]; rows.RemoveAt(i);rows.Insert(i+d,s);Refresh(true,i+d);
        }
        void Delete() {
            int i=steps.SelectedIndex;
            if (busy || Current.Mode==Mode.Rapid || i<0) return;
            rows.RemoveAt(i);Refresh(true,Math.Min(i,rows.Count-1));
        }
        void Selection() {
            int i=steps.SelectedIndex;
            bool valid=i>=0 && Current.Mode!=Mode.Rapid;
            Btn("Edit").IsEnabled=i>=0;
            Btn("Delete").IsEnabled=valid;
            Btn("Up").IsEnabled=valid && i>0;
            Btn("Down").IsEnabled=valid && i<rows.Count-1;
        }
        void SaveLater() { saveTimer.Stop();saveTimer.Start(); Txt("SaveInfo").Text="保存中…"; }
        void Save() {
            saveTimer.Stop();
            try {
                Lib.Save(file);Txt("SaveInfo").Text="已保存到本机"; Txt("SaveIcon").Text="\uE73E";
            } catch (Exception ex) {
                Txt("SaveInfo").Text="保存失败"; Txt("SaveIcon").Text="\uE7BA";Status(ex.Message,true);
            }
        }
        void Status(string msg,bool alert=false) {
            Txt("Status").Text=msg; Txt("Status").ToolTip=msg;
            Get<Ellipse>("Dot").Fill=ColorOf(alert ? "#DB4053" : busy ? "#315CE7" : "#13946D");
        }
        public void Refresh(bool changed,int select=-1) {
            updating=true;
            Macro m=Current;
            bool rapid=m.Mode==Mode.Rapid;
            plan=Plan.Build(m);
            rows=m.ActiveSteps();
            for (int i=0;i<rows.Count;i++) {
                Step s=rows[i];s.Number=i+1;
                s.Tint=i==plan.Last ? "#2452DF" : "#37445B";
                s.Duration=i==plan.Last ? (m.Latch ? "保持" : m.ChargeTime+" ms") : s.Kind==ActionType.Tap ? s.Hold+" ms" : "–";
            }
            macros.ItemsSource=Lib.Items;
            macros.Items.Refresh();macros.SelectedIndex=Lib.Index;
            Txt("Total").Text=Lib.Items.Count.ToString();
            Txt("MacroName").Text=m.Name;Txt("MacroName").ToolTip=m.Name;
            steps.ItemsSource=rows;steps.Items.Refresh();steps.SelectedIndex=select<rows.Count ? select : -1;
            if (steps.SelectedIndex>=0) steps.ScrollIntoView(steps.SelectedItem);
            Visible("Empty",rows.Count==0); Txt("Size").Text=rows.Count.ToString();
            Txt("AddText").Text=rapid ? "更换按键" : "添加动作";
            Get<RadioButton>(m.Mode.ToString()).IsChecked=true;
            Get<RadioButton>(m.HoldTrigger ? "Held" : "Toggle").IsChecked=true;
            Get<RadioButton>(m.Latch ? "Latch" : "Timed").IsChecked=true;
            Get<RadioButton>("Latch").IsEnabled=m.Mode==Mode.Once;
            Get<RadioButton>("Latch").Opacity=m.Mode==Mode.Once ? 1 : .45;
            Get<CheckBox>("Charge").IsChecked=m.Charge;
            Get<CheckBox>("Motion").IsChecked=Lib.Motion;
            Visible("Repeat",m.Mode!=Mode.Once); Visible("Burst",rapid); Visible("Charging",!rapid);
            Visible("ChargeOptions",m.Charge);Visible("ChargeField",!m.Latch);
            Btn("BurstKey").Content=Keys.Name(m.RapidKey);
            Get<TextBox>("Count").Text=m.Count.ToString();Get<TextBox>("Gap").Text=m.Gap.ToString();
            Get<TextBox>("ChargeTime").Text=m.ChargeTime.ToString();Get<TextBox>("RapidTime").Text=m.RapidTime.ToString();
            Txt("ChargeInfo").Text=plan.Last<0 ? "添加一个按键即可蓄力。" : "末键 "+rows[plan.Last].Label+(m.Latch ? " 将按住，停止时松开。" : " 将按住 "+m.ChargeTime+" 毫秒后松开。");
            Txt("TriggerHelp").Text=m.HoldTrigger ? "按住 F9 执行，松开立即停止。" : "按 F9 开始，再按一次停止。";
            Txt("Summary").Text=plan.Latch ? "保持到停止" : (rapid ? "每秒约 "+(1000.0/Math.Max(10,m.Gap+plan.Length)).ToString("0.#")+" 次" :
                "单轮 "+(plan.Length/1000.0).ToString("0.00")+" 秒");
            Selection(); Draw(); updating=false;
            Status(plan.Error ?? "就绪    在目标窗口按 F9 运行，按 F12 停止",plan.Error!=null && rows.Count!=0);
            if (changed) SaveLater();
        }

        void Place(FrameworkElement el,double x,double y) {
            Canvas.SetLeft(el,x);Canvas.SetTop(el,y);chart.Children.Add(el);
        }
        TextBlock Label(string text,double x,double y,string color) {
            var t=new TextBlock { Text=text,FontSize=11,Foreground=ColorOf(color),FontFamily=new FontFamily("Segoe UI, Microsoft YaHei UI") };
            Place(t,x,y);return t;
        }
        void Draw() {
            chart.Children.Clear();
            double w=chart.ActualWidth,h=chart.ActualHeight;
            if (w<80 || h<40 || plan==null) return;
            if (plan.Bars.Count==0) {
                Label(rows.Count==0 ? "添加按键后显示时序" : "当前序列没有按键",10,h/2-8,"#687791");return;
            }
            var last=plan.Bars.Last();
            long length=Math.Max(1,Math.Max(plan.Length,last.End));
            double left=plan.Bars.Any(b=>b.Step.Label.Length>2) ? 66 : 24;
            double width=w-left-3;
            int start=0;
            if (plan.Bars.Count>3) {
                int selected=plan.Bars.FindIndex(b=>b.Index==steps.SelectedIndex);
                start=Math.Min(plan.Bars.Count-3,Math.Max(0,selected-1));
            }
            int count=Math.Min(plan.Bars.Count,3);
            double lane=(h-21)/count;
            for (int i=0;i<=4;i++) {
                double x=left+i*width/4;
                Place(new System.Windows.Shapes.Line { Y2=h-21,Stroke=ColorOf("#D7DEEC"),StrokeDashArray=new DoubleCollection { 3,3 } },x,0);
                string time=length>=1000 ? (length*i/4000.0).ToString("0.##")+"s" : Math.Round(length*i/4.0)+"ms";
                var tick=Label(plan.Latch && i==4 ? "保持" : time,0,h-16,"#66738A");
                tick.Measure(new Size(double.PositiveInfinity,20));
                Canvas.SetLeft(tick,Math.Min(w-tick.DesiredSize.Width,x-tick.DesiredSize.Width/2));
            }
            for (int i=0;i<count;i++) {
                Span b=plan.Bars[i+start];bool charged=b.Index==plan.Last;
                double y=lane*(i+.5),bh=Math.Min(lane-6,25);
                var key=Label(b.Step.Label,1,y-8,"#344568");key.Width=left-4;key.TextTrimming=TextTrimming.CharacterEllipsis;key.FontWeight=FontWeights.Bold;key.FontSize=12;
                Place(new Border { Height=bh,Width=width,Background=ColorOf("#0B4964A6"),CornerRadius=new CornerRadius(4) },left,y-bh/2);
                double x=left+width*b.Start/length,barWidth=Math.Max(4,width*(b.End-b.Start)/length);
                string title=charged && plan.Latch ? "保持到停止" : (b.End-b.Start)+" ms";
                var bar=new Border { Background=ColorOf(charged ? "#315CE7" : "#87ABFF"),Height=bh,Width=barWidth,CornerRadius=new CornerRadius(4),
                    Cursor=Cursors.Hand,ToolTip=b.Step.Label+"    "+title,BorderThickness=new Thickness(b.Index==steps.SelectedIndex ? 1.5 : 0),BorderBrush=ColorOf("#173EA9") };
                if (barWidth>92) bar.Child=new TextBlock { Text=(charged && !plan.Latch && barWidth>125 ? "蓄力   " : "")+title,FontSize=11,Foreground=charged ? Brushes.White : ColorOf("#142A64"),HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center };
                bar.MouseLeftButtonDown+=delegate { if (!busy) { steps.SelectedIndex=b.Index;steps.ScrollIntoView(b.Step); } };
                Place(bar,Math.Min(left+width-barWidth,x),y-bh/2);
            }
        }
    }
}
