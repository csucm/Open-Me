using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;
using OpenRevo.Frontend;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private RefreshPrompt? refreshPrompt;
    private void CheckRefreshDialog()
    {
        if(refreshPrompt is {Submission.IsCompleted:true} completed){completed.Finish(false);refreshPrompt=null;}
        var trial=session.RefreshTrial;
        if(refreshPrompt is {} existing&&existing.Trial.Id!=trial?.Id)existing.Finish(false);
        if(trial!=null&&refreshPrompt==null&&dialogSurface==null)RunRefreshPrompt(trial);
    }
    private void RunRefreshPrompt(PanelRefreshTrial trial)
    {
        var prompt=refreshPrompt=new RefreshPrompt(this,trial);Task<bool> response;
        try{response=prompt.Run();}
        catch(Exception error)
        {
            prompt.Finish(false);response=Task.FromResult(false);
            MiniSession.RecordFailure("mini.refresh.dialog",error);ShowError(error.Message);
        }
        // Presentation failure still returns through the original Restore;
        // the Core's own deadline remains authoritative.
        prompt.Submission=session.CompleteRefreshResponseAsync(response);
        _=prompt.Submission.ContinueWith(_=>PostMessageW(window,UpdateMessage,0,0),TaskScheduler.Default);
    }
    private sealed class RefreshPrompt(MiniWindow owner,PanelRefreshTrial trial)
    {
        internal readonly PanelRefreshTrial Trial=trial;
        internal Task? Submission;
        private DialogSurface? surface;
        private readonly TaskCompletionSource<bool> answer=new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal Task<bool> Run()
        {
            surface=new(owner,new($"保留 {Trial.Target} Hz？","15 秒内确认，否则后台自动恢复原刷新率。"),
                [new("恢复"),new("保留",Primary:true)],index=>Finish(index==1),()=>Finish(false));
            owner.dialogSurface=surface;surface.Timeout=()=>Finish(false);surface.Open();
            if(SetTimer(surface.Window,1,(uint)RefreshTrialState.RemainingMilliseconds(Trial,DateTimeOffset.UtcNow,miniPolicy:true),0)==0)
                throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            return answer.Task;
        }
        internal void Finish(bool keep)
        {
            if(!answer.TrySetResult(keep))return;
            surface?.Finish();
        }
    }
    [DllImport("user32.dll")]private static extern nuint SetTimer(nint window,nuint id,uint milliseconds,nint callback);
    [DllImport("user32.dll")]private static extern bool KillTimer(nint window,nuint id);
}
