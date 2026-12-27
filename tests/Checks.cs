using System;
using System.Collections.Generic;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Runtime.InteropServices;
using System.IO;
using System.Linq;

namespace KeyFlow {
    class Checks {
        static int count;
        static void Expect(bool condition,string msg) {
            if (!condition) throw new Exception("FAILED "+msg);
            count++;Console.WriteLine("OK  "+msg);
        }
        static void Render(Editor ed,string name,int w,int h) {
            var el=(FrameworkElement)ed.Win.Content;
            el.Measure(new Size(w,h));el.Arrange(new Rect(0,0,w,h));el.UpdateLayout();
            ed.Refresh(false);
            el.Measure(new Size(w,h));el.Arrange(new Rect(0,0,w,h));el.UpdateLayout();
            var image=new RenderTargetBitmap(w,h,96,96,PixelFormats.Pbgra32);
            var vis=new DrawingVisual();
            using (var ctx=vis.RenderOpen()) {
                ctx.DrawRectangle(Brushes.White,null,new Rect(0,0,w,h));
                ctx.DrawRectangle(new VisualBrush(el),null,new Rect(0,0,w,h));
            }
            image.Render(vis);
            var enc=new PngBitmapEncoder(); enc.Frames.Add(BitmapFrame.Create(image));
            using (var f=File.Create(name)) enc.Save(f);
        }
        [STAThread] public static int Main() {
            try {
                var lib=Library.Examples();
                var m=lib.Items[0];
                var plan=Plan.Build(m);
                Expect(plan.Length==1200 && plan.Last==2 && plan.Events.Count==6 && plan.Error==null,"charged QWE");
                var burst=lib.Items[1];burst.Count=3;burst.Gap=1;burst.RapidTime=1;
                var log=new List<Stroke>();
                var player=new Player(log.Add,()=>true);
                player.Run(Plan.Build(burst));
                Expect(log.Count==6 && log.All(e=>e.Step.Code==1) && log.Last().Kind==ActionType.Up,"mouse rapid fire");
                var loop=lib.Items[2];loop.Gap=1;
                foreach (Step step in loop.Steps) {step.Wait=0;step.Hold=1;}
                log.Clear();player.Run(Plan.Build(loop));
                Expect(log.Count==20 && log[2].Step.Code==68,"fixed loops");
                loop.Count=0;log.Clear();
                player=new Player(s=>{log.Add(s);if(log.Count==7)player.Stop();},()=>true);
                player.Run(Plan.Build(loop));
                Expect(log.Count==8 && log.Last().Kind==ActionType.Up,"loop cancellation releases held key");
                var capture=new Capture();
                capture.Add(new Step{Kind=ActionType.Up,Code=66},1);
                capture.Add(new Step{Kind=ActionType.Down,Code=162},10);
                capture.Add(new Step{Kind=ActionType.Down,Code=162},20);
                capture.Add(new Step{Kind=ActionType.Down,Code=67},30);
                capture.Add(new Step{Kind=ActionType.Up,Code=67},52);
                capture.Finish(65);
                Expect(capture.Steps.Count==3 && capture.Steps[1].Hold==22 && capture.Steps[2].Wait==13,"record chord, repeat filter, release on finish");
                var chord=new Macro { Steps=capture.Steps,Charge=true,ChargeTime=1,Latch=true };
                var p=Plan.Build(chord);
                log.Clear();
                player=new Player(log.Add,()=>true);
                var worker=new Thread(()=>player.Run(p)); worker.Start();
                bool locked=SpinWait.SpinUntil(()=>player.Locked,1500);
                player.Stop();worker.Join();
                Expect(locked && log.Count==4 && log[2].Step.Code==162 && log[3].Step.Code==67 && log[3].Kind==ActionType.Up,"hold until stop");
                log.Clear();
                player=new Player(log.Add,()=>log.Count<2);
                player.Run(p);
                Expect(log.Count==4 && log[2].Step.Code==67 && log[3].Step.Code==162,"focus loss releases chord in reverse");
                var drag=new Capture();
                drag.Add(new Step{Kind=ActionType.Move},0);
                drag.Add(new Step{Kind=ActionType.Down,Code=1,At=true},20);
                drag.Add(new Step{Kind=ActionType.Move,X=50},40);
                drag.Add(new Step{Kind=ActionType.Up,Code=1,At=true,X=100},60);
                Expect(drag.Steps.Count==3 && drag.Steps[1].X==50,"record drag with motion disabled");
                var chargedDrag=Plan.Build(new Macro {Steps=drag.Steps,Charge=true});
                Expect(chargedDrag.Length==800 && chargedDrag.Events.Last().Kind==ActionType.Up,"timed charge with explicit release");
                Expect(Plan.Build(new Macro {Steps=new List<Step>{new Step{Kind=ActionType.Down}}}).Error!=null,"reject unbalanced press");
                Expect(Marshal.SizeOf(typeof(Native.Input))==(IntPtr.Size==8 ? 40 : 28),"Win32 INPUT layout");
                Expect(Native.Normalize(-1920,-1920,3840)>0 && Native.Normalize(1919,-1920,3840)<65536,"virtual desktop");
                Expect(Native.Button(Step.Tap(6,1,0),true).value.mouse.data==2,"mouse side button");
                string file=Path.GetFullPath("build/test.xml");
                lib.Save(file); lib.Save(file);
                var loaded=Library.Load(file);
                Expect(loaded.Items.Count==3 && loaded.Items[0].Name==m.Name && loaded.Items[0].Steps[1].Wait==100,"save, replace and load");
                var app=new Application();
                var editor=new Editor(Path.GetFullPath("build/default.xml"));
                var handle=new System.Windows.Interop.WindowInteropHelper(editor.Win).EnsureHandle();
                Expect(handle!=IntPtr.Zero,"native WPF window handle");
                var dialog=new Dialog(editor.Win,"test","OK");
                var popup=app.Windows.Cast<Window>().Single(w=>w!=editor.Win);
                popup.Opacity=0;
                popup.ShowActivated=false;
                popup.Loaded+=delegate {
                    var panel=(StackPanel)popup.Content;
                    var type=(ComboBox)((DockPanel)panel.Children[0]).Children[1];
                    type.SelectedIndex=3;
                    var footer=(StackPanel)panel.Children[panel.Children.Count-1];
                    ((Button)footer.Children[1]).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                };
                var edited=Step.Tap(65,10,2);
                Expect(dialog.Edit(edited,false) && edited.Kind==ActionType.Move && edited.At,"WPF action editor changes event type");
                Render(editor,"build/preview.png",1060,690);
                var records=(ListBox)editor.Win.FindName("Macros");
                records.SelectedIndex=1;
                Expect(editor.Lib.Index==1,"macro selection");
                Render(editor,"build/rapid.png",900,530);
                ((RadioButton)editor.Win.FindName("Loop")).IsChecked=true;
                Expect(editor.Lib.Items[1].Mode==Mode.Loop,"switch modes");
                records.SelectedIndex=0;
                var steps=(ListBox)editor.Win.FindName("Steps");
                steps.SelectedIndex=1;
                ((Button)editor.Win.FindName("Up")).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                Expect(editor.Lib.Items[0].Steps[0].Code==87,"reorder UI");
                ((RadioButton)editor.Win.FindName("Latch")).IsChecked=true;
                Expect(editor.Lib.Items[0].UntilStop,"enable latch");
                ((RadioButton)editor.Win.FindName("Loop")).IsChecked=true;
                Expect(!editor.Lib.Items[0].Latch && editor.Lib.Items[0].Charge,"loop switches to timed charge");
                ((RadioButton)editor.Win.FindName("Rapid")).IsChecked=true;
                Expect(steps.Items.Count==1 && editor.Lib.Items[0].Steps.Count==3,"rapid preserves sequence");
                ((RadioButton)editor.Win.FindName("Once")).IsChecked=true;
                Expect(steps.Items.Count==3,"switch back to saved sequence");
                Console.WriteLine(count+" tests passed");
                return 0;
            } catch(Exception ex) {Console.WriteLine(ex);return 1;}
        }
    }
}
