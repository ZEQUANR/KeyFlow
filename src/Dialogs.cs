using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace KeyFlow {
    internal class Dialog {
        Window win;
        StackPanel body;
        TextBlock warning;
        Button submit;
        public Dialog(Window owner,string title,string ok) {
            body=new StackPanel { Margin=new Thickness(24,17,24,22) };
            win=new Window { Title=title,Owner=owner,Content=body,Width=390,SizeToContent=SizeToContent.Height,
                ResizeMode=ResizeMode.NoResize,WindowStartupLocation=WindowStartupLocation.CenterOwner,
                FontFamily=owner.FontFamily,FontSize=13,Foreground=owner.Foreground,Background=Brushes.White,ShowInTaskbar=false };
            win.Resources.MergedDictionaries.Add(owner.Resources);
            warning=new TextBlock { TextWrapping=TextWrapping.Wrap,Foreground=Brushes.Firebrick,Margin=new Thickness(0,10,0,0) };
            submit=new Button { Content=ok,Style=(Style)owner.Resources["Primary"],MinWidth=84,IsDefault=true };
        }
        public void Note(string message) {
            body.Children.Add(new TextBlock { Text=message,TextWrapping=TextWrapping.Wrap,LineHeight=23 });
        }
        public DockPanel Field(string label,FrameworkElement input) {
            var d=new DockPanel { Margin=new Thickness(0,7,0,7) };
            d.Children.Add(new TextBlock { Text=label, Width=113,VerticalAlignment=VerticalAlignment.Center });
            d.Children.Add(input);
            body.Children.Add(d);
            return d;
        }
        public bool Show(Func<string> validate) {
            var row=new StackPanel { Orientation=Orientation.Horizontal,HorizontalAlignment=HorizontalAlignment.Right,Margin=new Thickness(0,12,0,0) };
            var cancel=new Button { Content="取消",IsCancel=true,MinWidth=76,Margin=new Thickness(0,0,9,0) };
            row.Children.Add(cancel);
            row.Children.Add(submit);
            body.Children.Add(warning);
            body.Children.Add(row);
            submit.Click+=delegate {
                string error=validate();
                if (error==null) win.DialogResult=true;
                else warning.Text=error;
            };
            return win.ShowDialog()==true;
        }
        public string AskName(string initial) {
            var box=new TextBox { Text=initial,MaxLength=40 };
            Field("宏名称",box);
            win.Loaded+=delegate { box.Focus(); box.SelectAll(); };
            return Show(()=>String.IsNullOrWhiteSpace(box.Text) ? "请填写名称" : null) ? box.Text.Trim() : null;
        }
        public bool Edit(Step s,bool rapid) {
            var kind=new ComboBox { ItemsSource=new[]{"敲击 / 点击","按下","松开","移动鼠标","垂直滚轮","水平滚轮"},SelectedIndex=(int)s.Kind,Height=32,VerticalContentAlignment=VerticalAlignment.Center };
            if (!rapid) Field("动作类型",kind);
            var key=new Button { Content=Keys.Name(s.Code),Focusable=true };
            var keyRow=Field("按键",key);
            var tip=new TextBlock { Text="点击上方按键框后，按键盘或在框内点击鼠标。", FontSize=12,Foreground=Brushes.DimGray,TextWrapping=TextWrapping.Wrap,Margin=new Thickness(0,2,0,9) };
            body.Children.Add(tip);
            bool listening=false;
            Action update=delegate {};
            Action refresh=delegate { key.Content=Keys.Name(s.Code);listening=false;submit.IsEnabled=true;update(); };
            key.Click+=delegate {
                listening=true;
                key.Content="等待输入…";
                submit.IsEnabled=false;
                key.Focus();
            };
            key.LostKeyboardFocus+=delegate { refresh(); };
            win.PreviewKeyDown+=(o,e)=>{
                if (!listening) return;
                e.Handled=true;
                var k=e.Key==Key.System ? e.SystemKey : e.Key==Key.ImeProcessed ? e.ImeProcessedKey : e.Key;
                int code=KeyInterop.VirtualKeyFromKey(k);
                if (!Keys.Valid(code)) { warning.Text="该按键为系统键或保留键，请换一个";return; }
                s.Code=code; s.Extended=Keys.Extended(code); warning.Text=""; refresh();
            };
            key.PreviewMouseDown+=(o,e)=>{
                if (!listening) return;
                e.Handled=true;
                s.Code=new[]{1,4,2,5,6}[(int)e.ChangedButton];
                s.Extended=false;
                warning.Text="";refresh();
            };
            if (rapid) return Show(()=>null);
            var wait=new TextBox { Text=s.Wait.ToString() };
            Field("执行前等待 (ms)",wait);
            var hold=new TextBox { Text=s.Hold.ToString() };
            var holdRow=Field("按住时长 (ms)",hold);
            var delta=new TextBox { Text=s.Delta.ToString() };
            var deltaRow=Field("滚动量 (±120)",delta);
            var at=new CheckBox { Content="指定鼠标坐标", IsChecked=s.At, VerticalContentAlignment=VerticalAlignment.Center };
            var atRow=Field("位置",at);
            var x=new TextBox { Text=s.X.ToString() };
            var y=new TextBox { Text=s.Y.ToString() };
            var xRow=Field("桌面 X",x);
            var yRow=Field("桌面 Y",y);
            update=delegate {
                s.Kind=(ActionType)kind.SelectedIndex;
                keyRow.Visibility=tip.Visibility=s.Button ? Visibility.Visible : Visibility.Collapsed;
                holdRow.Visibility=s.Kind==ActionType.Tap ? Visibility.Visible : Visibility.Collapsed;
                deltaRow.Visibility=s.Kind>=ActionType.Wheel ? Visibility.Visible : Visibility.Collapsed;
                atRow.Visibility=s.Mouse && s.Kind!=ActionType.Move ? Visibility.Visible : Visibility.Collapsed;
                xRow.Visibility=yRow.Visibility=s.Mouse && (at.IsChecked==true || s.Kind==ActionType.Move) ? Visibility.Visible : Visibility.Collapsed;
            };
            kind.SelectionChanged+=delegate { update(); };
            at.Click+=delegate { update(); };
            update();
            return Show(delegate {
                s.At=s.Mouse && (at.IsChecked==true || s.Kind==ActionType.Move);
                if (!Int32.TryParse(wait.Text,out s.Wait) || s.Wait<0 || s.Wait>600000) return "等待时间须为 0 至 600000 毫秒";
                if (s.Kind==ActionType.Tap && (!Int32.TryParse(hold.Text,out s.Hold) || s.Hold<1 || s.Hold>600000)) return "按住时长须为 1 至 600000 毫秒";
                if (s.At && (!Int32.TryParse(x.Text,out s.X) || !Int32.TryParse(y.Text,out s.Y))) return "坐标须为整数";
                if (s.Kind>=ActionType.Wheel && (!Int32.TryParse(delta.Text,out s.Delta) || s.Delta==0)) return "滚动量须为非零整数，120 为一格";
                return null;
            });
        }
    }
}
