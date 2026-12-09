using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private readonly record struct GlyphRun(string Text,nint Font,int Width);
    [StructLayout(LayoutKind.Sequential)]private struct TextSize{internal int Width,Height;}
    [StructLayout(LayoutKind.Sequential)]private struct TextMetric
    {
        internal int Height,Ascent,Descent,InternalLeading,ExternalLeading,AverageWidth,MaximumWidth,Weight,Overhang,DigitizedX,DigitizedY;
        internal ushort First,Last,Default,Break;
        internal byte Italic,Underline,Strikeout,Pitch,Charset;
    }
    private static List<GlyphRun> TextRuns(nint dc,string value,nint latin,nint cjk)
    {
        value=value.Replace('\r',' ').Replace('\n',' ').Replace('\t',' ');
        var result=new List<GlyphRun>();if(value.Length==0)return result;
        nint previous=SelectObject(dc,latin);
        try
        {
            var glyphs=new ushort[value.Length];
            bool mapped=GetGlyphIndicesW(dc,value,value.Length,glyphs,1)!=uint.MaxValue;
            int start=0;
            bool Fallback(int index)=>mapped?glyphs[index]==ushort.MaxValue:value[index] is >= '\u2e80' and <= '\u9fff' or >= '\uff00' and <= '\uffef';
            for(int end=1;end<=value.Length;end++)
            {
                if(end<value.Length&&Fallback(end)==Fallback(start))continue;
                nint selected=Fallback(start)?cjk:latin;SelectObject(dc,selected);
                string text=value[start..end];
                if(!GetTextExtentPoint32W(dc,text,text.Length,out var size))
                    throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                result.Add(new(text,selected,size.Width));start=end;
            }
            return result;
        }
        finally{SelectObject(dc,previous);}
    }
    private static int MeasureTextPixels(string value,nint latin,nint cjk)
    {
        nint dc=CreateCompatibleDC(0);if(dc==0)throw new System.ComponentModel.Win32Exception();
        try{return TextRuns(dc,value,latin,cjk).Sum(r=>r.Width);}finally{DeleteDC(dc);}
    }
    private static void DrawTextRuns(nint dc,string value,Rect bounds,nint latin,nint cjk,bool center=false,bool right=false)
    {
        var runs=TextRuns(dc,value,latin,cjk);if(runs.Count==0||bounds.Right<=bounds.Left||bounds.Bottom<=bounds.Top)return;
        int width=runs.Sum(r=>r.Width);
        // The line box belongs to the font pair, not to this frame's suffix.
        // Otherwise adding a Latin digit can move unchanged CJK text by a pixel.
        nint metricsPrevious=SelectObject(dc,latin);
        int ascent,descent;
        try
        {
            if(!GetTextMetricsW(dc,out var latinMetrics))throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            SelectObject(dc,cjk);
            if(!GetTextMetricsW(dc,out var cjkMetrics))throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            ascent=Math.Max(latinMetrics.Ascent,cjkMetrics.Ascent);
            descent=Math.Max(latinMetrics.Descent,cjkMetrics.Descent);
        }
        finally{SelectObject(dc,metricsPrevious);}
        int x=center?bounds.Left+(bounds.Right-bounds.Left-width)/2:right?bounds.Right-width:bounds.Left;
        int baseline=bounds.Top+(bounds.Bottom-bounds.Top-ascent-descent)/2+ascent;
        nint previous=SelectObject(dc,latin);uint alignment=SetTextAlign(dc,24); // one shared baseline, not per-run VCenter.
        try{foreach(var run in runs){SelectObject(dc,run.Font);ExtTextOutW(dc,x,baseline,4,ref bounds,run.Text,(uint)run.Text.Length,0);x+=run.Width;}}
        finally{SetTextAlign(dc,alignment);SelectObject(dc,previous);}
    }
    [DllImport("gdi32.dll",CharSet=CharSet.Unicode,SetLastError=true)]private static extern uint GetGlyphIndicesW(nint dc,string text,int count,[Out]ushort[] glyphs,uint flags);
    [DllImport("gdi32.dll",CharSet=CharSet.Unicode,SetLastError=true)]private static extern bool GetTextExtentPoint32W(nint dc,string text,int count,out TextSize size);
    [DllImport("gdi32.dll",SetLastError=true)]private static extern bool GetTextMetricsW(nint dc,out TextMetric metrics);
    [DllImport("gdi32.dll")]private static extern uint SetTextAlign(nint dc,uint alignment);
    [DllImport("gdi32.dll",CharSet=CharSet.Unicode)]private static extern bool ExtTextOutW(nint dc,int x,int y,uint options,ref Rect bounds,string text,uint count,nint spacing);
}
