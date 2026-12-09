using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using System.Runtime.InteropServices;
using Windows.System;
namespace OpenRevo.Native;

// Numeric/HEX entry needs no TextBox template. It commits once and retains an
// invalid edit for correction; observers never receive a fabricated zero.
internal sealed partial class PaintField:PaintButton
{
    private readonly TextBlock text=Paint.Text("");private string value="",editStart="";private bool editing,replace,edited;
    internal event Action<string>? Committed;
    internal Func<bool>? CanCommit { get; set; }
    internal Action<string>? CaptureDraft { get; set; }
    internal string Value{get=>value;set{if(!editing)SetText(value);}}
    internal TextAlignment ValueAlignment { get => text.TextAlignment; set => text.TextAlignment = value; }
    internal bool Hex{get;set;}
    internal PaintField(string name,string initial,Action<string>? commit=null):base(name)
    {
        Width=84;Content=text;StretchContent();text.TextAlignment=TextAlignment.Right;Value=initial;if(commit!=null)Committed+=commit;
        Click+=BeginEdit;GotFocus+=(_,_)=>BeginEdit();LostFocus+=(_,_)=>Commit();
        KeyDown+=async(_,e)=>
        {
            if(!IsEnabled)return;bool ctrl=(InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control)&Windows.UI.Core.CoreVirtualKeyStates.Down)!=0;
            if(ctrl&&e.Key==VirtualKey.A){BeginEdit();replace=true;e.Handled=true;return;}
            if(ctrl&&e.Key==VirtualKey.V){var clipboard=Windows.ApplicationModel.DataTransfer.Clipboard.GetContent();if(clipboard.Contains(Windows.ApplicationModel.DataTransfer.StandardDataFormats.Text)){string input=await clipboard.GetTextAsync();Edit(input.Trim());}e.Handled=true;return;}
            bool plain=!ctrl&&(InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Shift)&Windows.UI.Core.CoreVirtualKeyStates.Down)==0&&(InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Menu)&Windows.UI.Core.CoreVirtualKeyStates.Down)==0;
            string? next=e.Key switch{>=VirtualKey.Number0 and <=VirtualKey.Number9=>((int)e.Key-(int)VirtualKey.Number0).ToString(),>=VirtualKey.NumberPad0 and <=VirtualKey.NumberPad9=>((int)e.Key-(int)VirtualKey.NumberPad0).ToString(),VirtualKey.Decimal=>".",VirtualKey.Subtract=>"-",(VirtualKey)190 when plain=>".",(VirtualKey)189 when plain=>"-",>=VirtualKey.A and <=VirtualKey.F when Hex=>e.Key.ToString(),_=>null};
            if(next!=null){Edit(next);e.Handled=true;}else if(e.Key==VirtualKey.Back){BeginEdit();SetText(replace?"":value.Length>0?value[..^1]:"");replace=false;edited=true;e.Handled=true;}else if(e.Key==VirtualKey.Escape){if(editing)SetText(editStart);editing=edited=false;replace=true;e.Handled=true;}else if(e.Key==VirtualKey.Enter){Commit();e.Handled=true;}
        };
    }
    private bool Allowed(string input)=>input.All(c=>char.IsDigit(c)||c is '.' or '-'||Hex&&(c is >= 'a' and <= 'f' or >= 'A' and <= 'F' or '#'));
    private void BeginEdit(){if(editing)return;editStart=value;editing=true;replace=true;}
    private void SetText(string next)
    {
        string previous=value;value=next;text.Text=next;
        if(previous!=next&&FrameworkElementAutomationPeer.FromElement(this) is {} peer)
            peer.RaisePropertyChangedEvent(ValuePatternIdentifiers.ValueProperty,previous,next);
    }
    private void Edit(string input){if(Allowed(input)){BeginEdit();SetText((replace?"":value)+input);replace=false;edited=true;}}
    private void Commit(){if(!editing||CanCommit?.Invoke()==false)return;bool changed=edited;editing=edited=false;replace=true;if(changed)Committed?.Invoke(value);}

    protected override AutomationPeer OnCreateAutomationPeer()=>new PaintFieldPeer(this);
    private sealed partial class PaintFieldPeer(PaintField owner):FrameworkElementAutomationPeer(owner),IValueProvider
    {
        protected override string GetClassNameCore()=>"OpenRevo.Field";
        protected override AutomationControlType GetAutomationControlTypeCore()=>AutomationControlType.Edit;
        protected override object GetPatternCore(PatternInterface pattern)=>pattern==PatternInterface.Value?this:base.GetPatternCore(pattern);
        public bool IsReadOnly=>!owner.IsEnabled||owner.CanCommit?.Invoke()==false;
        public string Value=>owner.Value;
        public void SetValue(string value)
        {
            if(!owner.IsEnabled)throw new COMException("The field is disabled.",unchecked((int)0x80040200));
            if(owner.CanCommit?.Invoke()==false)throw new InvalidOperationException("The field cannot commit now.");
            if(value is null||!owner.Allowed(value))throw new ArgumentException("The value contains unsupported characters.",nameof(value));
            owner.BeginEdit();owner.SetText(value);owner.replace=false;owner.edited=true;owner.Commit();
        }
    }

    internal void SaveDraftOnHide()
    {
        if (editing && edited) CaptureDraft?.Invoke(value);
    }
}
