using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;


#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

namespace OpenRevo.Native;

public enum DiagnosticExportScope { Basic, Standard, Full }

public static class DiagnosticReportScope
{
    public static void Apply(JsonObject report,DiagnosticExportScope scope)
    {
        report["exportScope"]=scope switch{DiagnosticExportScope.Basic=>"basic",DiagnosticExportScope.Standard=>"standard",DiagnosticExportScope.Full=>"full",_=>throw new ArgumentOutOfRangeException(nameof(scope))};
        foreach(string key in new[]{"logs","panelLogs","logging"})
        {
            if(scope==DiagnosticExportScope.Basic){report.Remove(key);continue;}
            if(scope==DiagnosticExportScope.Full||report[key] is not JsonObject logs)continue;
            if(logs["current"]?["events"] is JsonArray events)
            {
                int omitted=0;
                for(int i=events.Count-1;i>=0;i--)if(DebugEntry(events[i])){events.RemoveAt(i);omitted++;}
                logs["current"]!["scopeOmittedEvents"]=omitted;
            }
            if(logs["files"] is not JsonArray files)continue;
            for(int i=files.Count-1;i>=0;i--)
            {
                var file=files[i]!;string name=file["name"]?.GetValue<string>()??"";
                bool textLog=name is "native.log" or "core.log";
                if((!textLog&&!name.Contains(".jsonl",StringComparison.Ordinal))||file["content"] is not JsonValue value||!value.TryGetValue<string>(out var content))continue;
                var retained=new StringBuilder();int omitted=0;bool keepText=false;
                foreach(string line in content.Split('\n'))
                {
                    if(line.Length==0)continue;
                    bool keep;
                    if(textLog)
                    {
                        if(TextLevel(name,line) is {} level)keepText=level is not ("DEBUG" or "TRACE");
                        keep=keepText;
                    }
                    else
                    {
                        keep=true;try{keep=!DebugEntry(JsonNode.Parse(line));}catch(JsonException){ }
                    }
                    if(!keep)omitted++;else retained.Append(line).Append('\n');
                }
                string filtered=retained.ToString();file["content"]=filtered;
                file["exportedBytes"]=Encoding.UTF8.GetByteCount(filtered);file["scopeOmittedLines"]=omitted;
            }
        }
        DiagnosticLog.SanitizeReport(report);
        // Redaction can change UTF-8 length even after scope filtering.
        foreach(string key in new[]{"logs","panelLogs","logging"})
            if(report[key] is JsonObject logs && logs["files"] is JsonArray files)
                foreach(var file in files.OfType<JsonObject>())
                    if(file["exportedBytes"] != null && file["content"] is JsonValue value &&
                        value.TryGetValue<string>(out var content))
                        file["exportedBytes"]=Encoding.UTF8.GetByteCount(content);
    }
    private static string? TextLevel(string name,string line)
    {
        int start,end;
        if(name=="core.log")
        {
            int close=line.IndexOf(']');
            if(line.Length==0||line[0]!='['||close<2||close+2>=line.Length||line[close+1]!=' '||line[close+2]!='[')return null;
            foreach(char c in line.AsSpan(1,close-1))if(!char.IsAsciiDigit(c)&&c!='.')return null;
            start=close+3;end=line.IndexOf(']',start);
        }
        else
        {
            int space=line.IndexOf(' ');if(space<0||!DateTimeOffset.TryParse(line[..space],out _))return null;
            start=space+1;end=line.IndexOf(' ',start);
        }
        if(end<=start)return null;
        string level=line[start..end].ToUpperInvariant();return level is "INFO" or "WARN" or "ERROR" or "PANIC" or "DEBUG" or "TRACE"?level:null;
    }
    private static bool DebugEntry(JsonNode? entry)=>entry is JsonObject fields&&fields["level"] is JsonValue value&&value.TryGetValue<string>(out var level)&&
        (level.Equals("debug",StringComparison.OrdinalIgnoreCase)||level.Equals("trace",StringComparison.OrdinalIgnoreCase));
}
