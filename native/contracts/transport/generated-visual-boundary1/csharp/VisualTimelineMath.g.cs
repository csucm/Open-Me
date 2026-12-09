// Generated from visual-timeline.rules.json; no product clock/native calls.
#nullable enable
using System;
namespace OpenRevo.ResidentProtocol;
public static class VisualTimelineMath
{
    public static double Progress(double progress,bool target_mini,long start,long timestamp,long ticksPerSecond,double rate)
    {
        if (!double.IsFinite(progress)||progress<0||progress>1||ticksPerSecond<=0||start<0||timestamp<0||!(rate==1.5 || rate==1.0 || rate==0.625)) throw new ArgumentOutOfRangeException();
        double frequency=ticksPerSecond;
        double result=Math.Clamp((progress+(target_mini ? (((((timestamp <= start ? 0.0 : (double)unchecked((ulong)timestamp-(ulong)start))*1000.0)/frequency)*rate)/220.0) : (-(((((timestamp <= start ? 0.0 : (double)unchecked((ulong)timestamp-(ulong)start))*1000.0)/frequency)*rate)/220.0)))),0.0,1.0);
        return result==0?0d:result;
    }
    public static string Clock(long start,long now,long frequency,long deadline)
    {
        if(start<0||now<0||frequency<=0||deadline<start)return "ClockMismatch";
        if(now<start && (Int128)start-now>1)return "ClockFuture";
        if(now>=start && 2*((Int128)now-start)>3*(Int128)frequency)return "ClockStale";
        return now>=deadline?"Expired":"Valid";
    }
    public static double Smooth(double value)=>((Math.Clamp(value,0.0,1.0)*Math.Clamp(value,0.0,1.0))*(3.0-(2.0*Math.Clamp(value,0.0,1.0))));
}
