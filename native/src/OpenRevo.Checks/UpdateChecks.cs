using System.Net;
using System.Security.Cryptography;
using System.Text.Json;
using OpenRevo.Core;

internal static class UpdateChecks
{
    public static async Task Signatures(string manifestPath,string output)
    {
        string signed=File.ReadAllText(manifestPath);
        var envelope=JsonSerializer.Deserialize<Dictionary<string,JsonElement>>(signed)!;
        var checks=new List<object>();
        async Task Check(string name,Func<Task> action){try{await action();checks.Add(new{name,passed=true});}catch(Exception error){checks.Add(new{name,passed=false,error=error.ToString()});}}
        static void Assert(bool valid){if(!valid)throw new Exception("Assertion failed");}
        var release=ReleaseUpdater.ParseSignedCatalog(signed,new(0,0,0))!;
        await Check("Pinned publisher accepts authentic catalog",()=>{Assert(release.Tag=="native-v0.7.1");return Task.CompletedTask;});
        await Check("Signed catalog cannot downgrade or reinstall",()=>{Assert(ReleaseUpdater.ParseSignedCatalog(signed,release.Version)==null);return Task.CompletedTask;});
        foreach(string field in new[]{"Payload","Signature"})await Check("Tampered "+field+" is rejected",()=>
        {
            var changed=envelope.ToDictionary(p=>p.Key,p=>(object)p.Value);
            byte[] bytes=Convert.FromBase64String(envelope[field].GetString()!);bytes[^1]^=1;changed[field]=Convert.ToBase64String(bytes);
            try{ReleaseUpdater.ParseSignedCatalog(JsonSerializer.Serialize(changed),new(0,0,0));throw new Exception("accepted");}catch(IOException){}
            return Task.CompletedTask;
        });
        await Check("Domestic checks work with GitHub unavailable",async()=>
        {
            using var fixture=new MirrorFixture((request,_)=>
            {
                Assert(request.RequestUri?.AbsoluteUri=="https://gitee.com/api/v5/repos/ysrx2004/open-revo-winui3/contents/update-manifest.json?ref=master");
                return new(HttpStatusCode.OK){Content=new StringContent(JsonSerializer.Serialize(new{encoding="base64",content=Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes(signed))}))};
            });
            using var http=new HttpClient(fixture);
            Assert((await new ReleaseUpdater(http).CheckAsync(new(0,0,0)))?.Tag==release.Tag&&fixture.Calls==1);
        });
        await Check("Invalid domestic signature falls back to GitHub",async()=>
        {
            using var fixture=new MirrorFixture((request,_)=>request.RequestUri?.Host=="gitee.com"
                ?new(HttpStatusCode.OK){Content=new StringContent("{\"encoding\":\"base64\",\"content\":\"e30=\"}")}
                :new(HttpStatusCode.OK){Content=new StringContent(System.Text.Encoding.UTF8.GetString(Convert.FromBase64String(envelope["Payload"].GetString()!)))});
            using var http=new HttpClient(fixture);
            Assert((await new ReleaseUpdater(http).CheckAsync(new(0,0,0)))?.Tag==release.Tag&&fixture.Calls==2);
        });
        bool passed=checks.All(c=>JsonSerializer.SerializeToElement(c).GetProperty("passed").GetBoolean());
        File.WriteAllText(output,JsonSerializer.Serialize(new{allPassed=passed,hardwareAccess=false,installerLaunches=0,checks},new JsonSerializerOptions{WriteIndented=true}));
        Environment.ExitCode=passed?0:1;
    }
    public static async Task Run(string output)
    {
        var results=new List<object>();
        void Check(string name,Action action){try{action();results.Add(new{name,passed=true});}catch(Exception error){results.Add(new{name,passed=false,error=error.Message});}}
        static void Assert(bool valid){if(!valid)throw new Exception("Assertion failed");}
        byte[] data=System.Text.Encoding.UTF8.GetBytes("inert-test-content-not-an-installer");
        string sha=Convert.ToHexString(SHA256.HashData(data));
        object Release(string tag="native-v0.9.7",bool draft=false,string? url=null,string? hash=null,long? size=null)=>new{tag_name=tag,draft,prerelease=true,assets=new[]{new{name="Open-Revo-0.9.7-Setup-x64.exe",browser_download_url=url??$"https://github.com/{ReleaseUpdater.Repository}/releases/download/native-v0.9.7/Open-Revo-0.9.7-Setup-x64.exe",size=size??data.Length,digest="sha256:"+(hash??sha)}}};
        string Json(params object[] values)=>JsonSerializer.Serialize(values);
        var release=ReleaseUpdater.ParseReleases(Json(Release()),new Version(0,9,6))!;
        Check("Native prerelease is selected",()=>Assert(release.Version==new Version(0,9,7)));
        Check("GitHub repository casing does not reject own release",()=>Assert(ReleaseUpdater.ParseReleases(
            Json(Release(url:$"https://github.com/csucm/open-revo-WinUI3/releases/download/native-v0.9.7/Open-Revo-0.9.7-Setup-x64.exe")),new(0,9,6))?.Version==release.Version));
        Check("Current version never reinstalls",()=>Assert(ReleaseUpdater.ParseReleases(Json(Release()),new Version(0,9,7))==null));
        object PublicRelease(string version)=>new{tag_name="native-v"+version,draft=false,prerelease=true,assets=new[]{new{name=$"Open-Revo-{version}-Setup-x64.exe",browser_download_url=$"https://github.com/{ReleaseUpdater.Repository}/releases/download/native-v{version}/Open-Revo-{version}-Setup-x64.exe",size=data.Length,digest="sha256:"+sha}}};
        Check("Public 0.6.10 follows 0.6.9 numerically",()=>Assert(ReleaseUpdater.ParseReleases(Json(PublicRelease("0.6.8"),PublicRelease("0.6.9"),PublicRelease("0.6.10")),new Version(0,6,9))?.Version==new Version(0,6,10)));
        Check("Draft and upstream tag are ignored",()=>Assert(ReleaseUpdater.ParseReleases(Json(Release(draft:true),Release("v0.9.7")),new Version(0,9,6))==null));
        foreach(var (name,item) in new[]{("foreign URL",Release(url:"https://example.com/setup.exe")),("bad hash",Release(hash:"bad")),("oversize",Release(size:ReleaseUpdater.MaximumInstallerSize+1))})
            Check("Reject "+name,()=>{try{ReleaseUpdater.ParseReleases(Json(item),new Version(0,9,6));throw new Exception("accepted");}catch(IOException){}});
        string directory=Path.Combine(Path.GetDirectoryName(Path.GetFullPath(output))!,"fixtures",Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        var caches=new List<string>();
        string Cache() { string path=Path.Combine(directory,Guid.NewGuid().ToString("N")); caches.Add(path); return path; }
        async Task DownloadCheck(string name,byte[] bytes,bool expectSuccess,bool cancel=false)
        {
            try
            {
                using var http=new HttpClient(new Fixture(bytes));
                using var stop=new CancellationTokenSource();if(cancel)stop.Cancel();
                try
                {
                    var actual=await new ReleaseUpdater(http).DownloadAsync(release,Cache(),null,stop.Token);
                    Assert(expectSuccess&&File.ReadAllBytes(actual.Path).SequenceEqual(data));
                }
                catch(Exception error) when(error is IOException or OperationCanceledException){Assert(!expectSuccess);}
                results.Add(new{name,passed=true});
            }catch(Exception error){results.Add(new{name,passed=false,error=error.Message});}
        }
        await DownloadCheck("Valid download verifies before promotion",data,true);
        await DownloadCheck("Corrupt download never promotes",new byte[data.Length],false);
        await DownloadCheck("Truncated download never promotes",data[..^1],false);
        await DownloadCheck("Overlong download never promotes",data.Concat(new byte[]{0}).ToArray(),false);
        await DownloadCheck("Cancellation never promotes",data,false,true);
        async Task Scenario(string name, Func<Task> action)
        {
            try { await action(); results.Add(new { name, passed=true }); }
            catch(Exception error) { results.Add(new { name, passed=false, error=error.ToString() }); }
        }
        HttpResponseMessage Whole(byte[]? bytes=null) => new(HttpStatusCode.OK) { Content=new ByteArrayContent(bytes??data) };
        HttpResponseMessage Tail(long offset, long? declaredStart=null)
        {
            var response=new HttpResponseMessage(HttpStatusCode.PartialContent) { Content=new ByteArrayContent(data[(int)offset..]) };
            response.Content.Headers.ContentRange=new System.Net.Http.Headers.ContentRangeHeaderValue(declaredStart??offset,data.Length-1,data.Length);
            return response;
        }
        foreach(bool supportsRange in new[]{true,false})
            await Scenario(supportsRange?"Interrupted transfer resumes exact range":"Ignored range preserves progress without duplicate bytes",async()=>
            {
                using var fixture=new Sequence((request,attempt)=>
                {
                    if(attempt==1)return new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))};
                    Assert(request.Headers.Range?.Ranges.Single().From==9);
                    return supportsRange?Tail(9):Whole();
                });
                using var http=new HttpClient(fixture);
                var actual=await new ReleaseUpdater(http).DownloadAsync(release,Cache());
                Assert(fixture.Calls==2&&File.ReadAllBytes(actual.Path).SequenceEqual(data));
            });
        await Scenario("Repeated interruption while replaying prefix retains completed bytes",async()=>
        {
            string cache=Cache();
            using var fixture=new Sequence((request,attempt)=>
            {
                if(attempt==1)return new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))};
                Assert(request.Headers.Range?.Ranges.Single().From==9);
                if(attempt==2)return new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,5))};
                Assert(new FileInfo(Directory.GetFiles(cache,"installer.partial",SearchOption.AllDirectories).Single()).Length==9);
                return Tail(9);
            });
            using var http=new HttpClient(fixture);
            var actual=await new ReleaseUpdater(http).DownloadAsync(release,cache);
            Assert(fixture.Calls==3&&File.ReadAllBytes(actual.Path).SequenceEqual(data));
        });
        await Scenario("Mismatched Content-Range never promotes",async()=>
        {
            using var fixture=new Sequence((_,attempt)=>attempt==1
                ?new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))}:Tail(9,8));
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).DownloadAsync(release,Cache()); throw new Exception("accepted"); }
            catch(IOException) { Assert(fixture.Calls==2); }
        });
        await Scenario("Transient server failure recovers",async()=>
        {
            using var fixture=new Sequence((_,attempt)=>attempt==1?new(HttpStatusCode.ServiceUnavailable):Whole());
            using var http=new HttpClient(fixture);
            await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==2);
        });
        foreach(var code in new[]{HttpStatusCode.Forbidden,HttpStatusCode.TooManyRequests,HttpStatusCode.NotFound})
            await Scenario($"HTTP {(int)code} is not hammered",async()=>
            {
                using var fixture=new Sequence((_,_)=>new(code));
                using var http=new HttpClient(fixture);
                try { await new ReleaseUpdater(http).DownloadAsync(release,Cache()); throw new Exception("accepted"); }
                catch(IOException) { Assert(fixture.Calls==1); }
            });
        await Scenario("Persistent network failure stops at three attempts",async()=>
        {
            using var fixture=new Sequence((_,_)=>throw new HttpRequestException("inert connection failure"));
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).DownloadAsync(release,Cache()); throw new Exception("accepted"); }
            catch(IOException) { Assert(fixture.Calls==3); }
        });
        await Scenario("Body read timeout recovers through retry",async()=>
        {
            using var fixture=new Sequence((_,attempt)=>attempt==1
                ?new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9,timeout:true))}:Tail(9));
            using var http=new HttpClient(fixture);
            await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==2);
        });
        await Scenario("Cancellation during body read prevents retry",async()=>
        {
            using var stop=new CancellationTokenSource();
            using var fixture=new Sequence((_,_)=>new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9,stop:stop))});
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).DownloadAsync(release,Cache(),token:stop.Token); throw new Exception("accepted"); }
            catch(OperationCanceledException) { Assert(fixture.Calls==1); }
        });
        await Scenario("Login HTML cannot become an installer",async()=>
        {
            using var fixture=new Sequence((_,_)=>new(HttpStatusCode.OK){Content=new StringContent(new string('x',data.Length),System.Text.Encoding.UTF8,"text/html")});
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).DownloadAsync(release,Cache()); throw new Exception("accepted"); }
            catch(IOException) { Assert(fixture.Calls==1); }
        });
        await Scenario("Corrupt suffix fails whole file hash",async()=>
        {
            using var fixture=new Sequence((_,attempt)=>
            {
                if(attempt==1)return new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))};
                var response=Tail(9); response.Content=new ByteArrayContent(new byte[data.Length-9]);
                response.Content.Headers.ContentRange=new System.Net.Http.Headers.ContentRangeHeaderValue(9,data.Length-1,data.Length);
                return response;
            });
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).DownloadAsync(release,Cache()); throw new Exception("accepted"); }
            catch(IOException) { Assert(fixture.Calls==2); }
        });
        await Scenario("Catalog request recovers from transient failure",async()=>
        {
            using var fixture=new Sequence((_,attempt)=>attempt==1?new(HttpStatusCode.BadGateway):new(HttpStatusCode.OK){Content=new StringContent(Json(Release()))});
            using var http=new HttpClient(fixture);
            Assert((await new ReleaseUpdater(http).CheckAsync(new(0,9,6)))?.Version==release.Version&&fixture.Calls==2);
        });
        await Scenario("Catalog rate limiting does not retry",async()=>
        {
            using var fixture=new Sequence((_,_)=>new(HttpStatusCode.TooManyRequests));
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).CheckAsync(new(0,9,6)); throw new Exception("accepted"); }
            catch(IOException) { Assert(fixture.Calls==1); }
        });
        await Scenario("Verified mirror bytes need no GitHub download",async()=>
        {
            using var fixture=new MirrorFixture((request,_)=>
            {
                Assert(request.RequestUri?.AbsoluteUri=="https://gitee.com/ysrx2004/open-revo-winui3/releases/download/native-v0.9.7/Open-Revo-0.9.7-Setup-x64.exe");
                return Whole();
            });
            using var http=new HttpClient(fixture);
            var actual=await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==1&&File.ReadAllBytes(actual.Path).SequenceEqual(data));
        });
        await Scenario("Mirror missing falls back to verified GitHub",async()=>
        {
            using var fixture=new MirrorFixture((request,_)=>request.RequestUri?.Host=="gitee.com"?new(HttpStatusCode.NotFound):Whole());
            using var http=new HttpClient(fixture);
            await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==2);
        });
        await Scenario("Mirror login page falls back without executing HTML",async()=>
        {
            using var fixture=new MirrorFixture((request,_)=>request.RequestUri?.Host=="gitee.com"
                ?new(HttpStatusCode.OK){Content=new StringContent(new string('x',data.Length),System.Text.Encoding.UTF8,"text/html")}:Whole());
            using var http=new HttpClient(fixture);
            await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==2);
        });
        await Scenario("Broken mirror resumes on GitHub with whole hash",async()=>
        {
            using var fixture=new MirrorFixture((request,_)=>
            {
                if(request.RequestUri?.Host=="gitee.com")return new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))};
                Assert(request.Headers.Range?.Ranges.Single().From==9); return Tail(9);
            });
            using var http=new HttpClient(fixture);
            await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==4);
        });
        await Scenario("Domestic mirror resumes before trying GitHub",async()=>
        {
            using var fixture=new MirrorFixture((request,attempt)=>
            {
                Assert(request.RequestUri?.Host=="gitee.com");
                if(attempt==1)return new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))};
                Assert(request.Headers.Range?.Ranges.Single().From==9);return Tail(9);
            });
            using var http=new HttpClient(fixture);
            await new ReleaseUpdater(http).DownloadAsync(release,Cache());
            Assert(fixture.Calls==2);
        });
        await Scenario("Failed connection retains bounded progress for manual retry",async()=>
        {
            string cache=Cache();
            using(var fixture=new Sequence((_,attempt)=>attempt==1
                ?new(HttpStatusCode.OK){Content=new StreamContent(new Interrupted(data,9))}:new(HttpStatusCode.ServiceUnavailable)))
            using(var http=new HttpClient(fixture))
            {
                try{await new ReleaseUpdater(http).DownloadAsync(release,cache);throw new Exception("accepted");}
                catch(IOException){Assert(fixture.Calls==3);}
            }
            Assert(new FileInfo(Directory.GetFiles(cache,"installer.partial",SearchOption.AllDirectories).Single()).Length==9);
            using var resume=new MirrorFixture((request,_)=>{Assert(request.Headers.Range?.Ranges.Single().From==9);return Tail(9);});
            using var connection=new HttpClient(resume);
            var actual=await new ReleaseUpdater(connection).DownloadAsync(release,cache);
            Assert(resume.Calls==1&&File.ReadAllBytes(actual.Path).SequenceEqual(data));
        });
        await Scenario("Mirror corruption is blocked by GitHub digest",async()=>
        {
            using var fixture=new MirrorFixture((_,_)=>Whole(new byte[data.Length]));
            using var http=new HttpClient(fixture);
            try { await new ReleaseUpdater(http).DownloadAsync(release,Cache()); throw new Exception("accepted"); }
            catch(IOException) { Assert(fixture.Calls==1); }
        });
        await Scenario("Cleanup preserves diagnostics and unknown files",()=>
        {
            string cache=Cache(),folder=Path.Combine(cache,Guid.NewGuid().ToString("N"));Directory.CreateDirectory(folder);
            File.WriteAllText(Path.Combine(folder,"installer.partial"),"inert");
            File.WriteAllText(Path.Combine(folder,"install.log"),"keep diagnostics");
            File.WriteAllText(Path.Combine(folder,"unrelated.txt"),"keep unknown file");
            ReleaseUpdater.CleanDownloadCache(cache);
            Assert(!File.Exists(Path.Combine(folder,"installer.partial"))&&File.Exists(Path.Combine(folder,"install.log"))&&File.Exists(Path.Combine(folder,"unrelated.txt")));
            return Task.CompletedTask;
        });
        await Scenario("Cleanup refuses an active download lease",()=>
        {
            string cache=Cache(),folder=Path.Combine(cache,Guid.NewGuid().ToString("N"));Directory.CreateDirectory(folder);
            string partial=Path.Combine(folder,"installer.partial");File.WriteAllText(partial,"inert");
            using var lease=new FileStream(Path.Combine(folder,"download.lock"),FileMode.CreateNew,FileAccess.ReadWrite,FileShare.None);
            try{ReleaseUpdater.CleanDownloadCache(cache);throw new Exception("accepted");}catch(IOException){Assert(File.Exists(partial));}
            return Task.CompletedTask;
        });
        foreach(string cache in caches)ReleaseUpdater.CleanDownloadCache(cache);
        Check("Cancel or exit cleanup removes partial and verified installers",()=>Assert(
            !Directory.EnumerateFiles(directory,"*.partial",SearchOption.AllDirectories).Any()&&
            !Directory.EnumerateFiles(directory,"Open-Revo-Setup-x64.exe",SearchOption.AllDirectories).Any()));
        Check("Installer helper quotes paths and waits parent",()=>{
            string script=ReleaseUpdater.BuildInstallScript(new(release,@"C:\test's folder\setup.exe"),@"C:\target's folder",123,456);
            Assert(script.Contains("test''s folder")&&script.Contains("target''s folder")&&script.Contains("WaitForExit(120000)")&&script.Contains("ComputeHash($stream)")&&script.Contains("$stream.Dispose()")&&script.Contains("$sha.Dispose()")&&!script.Contains("Get-FileHash")&&!script.Contains("Stop-Process")&&script.Contains("/NOCLOSEAPPLICATIONS")&&script.Contains("Remove-Item -LiteralPath $installer -Force -ErrorAction Stop")&&!script.Contains("-Recurse"));
        });
        // Test the helper's PowerShell logic with Start-Process replaced by a
        // fixture. This never executes an installer or closes a real process.
        string inert=Path.Combine(directory,"fixture.exe");File.WriteAllBytes(inert,data);
        string helper=ReleaseUpdater.BuildInstallScript(new(release,inert),directory,int.MaxValue,0);
        string mock="function Start-Process { param($FilePath,$ArgumentList,[switch]$PassThru,[switch]$Wait,$WindowStyle) Set-Content -LiteralPath '"+Path.Combine(directory,"mock-start.txt").Replace("'","''")+"' -Value $ArgumentList; [pscustomobject]@{ExitCode=0} }\n";
        File.WriteAllText(Path.ChangeExtension(output,"helper.ps1"),mock+helper);
        // Retain only inert fixture files under a uniquely named temp folder.
        bool passed=results.All(r=>JsonSerializer.SerializeToElement(r).GetProperty("passed").GetBoolean());
        File.WriteAllText(output,JsonSerializer.Serialize(new{allPassed=passed,installerLaunches=0,checks=results},new JsonSerializerOptions{WriteIndented=true}));
        Environment.ExitCode=passed?0:1;
    }
    private sealed class Fixture(byte[] content):HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken token){token.ThrowIfCancellationRequested();return Task.FromResult(request.RequestUri?.Host=="gitee.com"?new(HttpStatusCode.NotFound):new HttpResponseMessage(HttpStatusCode.OK){Content=new ByteArrayContent(content)});}
    }
    private sealed class Sequence(Func<HttpRequestMessage,int,HttpResponseMessage> respond):HttpMessageHandler
    {
        public int Calls { get; private set; }
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken token)
        { token.ThrowIfCancellationRequested(); return Task.FromResult(request.RequestUri?.Host=="gitee.com"?new(HttpStatusCode.NotFound):respond(request,++Calls)); }
    }
    private sealed class MirrorFixture(Func<HttpRequestMessage,int,HttpResponseMessage> respond):HttpMessageHandler
    {
        public int Calls { get; private set; }
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken token)
        { token.ThrowIfCancellationRequested(); return Task.FromResult(respond(request,++Calls)); }
    }
    private sealed class Interrupted(byte[] bytes,int boundary,bool timeout=false,CancellationTokenSource? stop=null):MemoryStream(bytes)
    {
        public override ValueTask<int> ReadAsync(Memory<byte> buffer,CancellationToken token=default)
        {
            if(Position>=boundary)
            {
                stop?.Cancel(); token.ThrowIfCancellationRequested();
                if(timeout)throw new TaskCanceledException("inert idle timeout");
                throw new IOException("inert broken connection");
            }
            return base.ReadAsync(buffer[..Math.Min(buffer.Length,boundary-(int)Position)],token);
        }
    }
}
