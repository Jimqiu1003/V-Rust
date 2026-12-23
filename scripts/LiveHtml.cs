using System;
using System.IO;
using System.Drawing;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;

// One private renderer and browser profile per confirmed Preview session.
sealed class LiveHtml : Form {
    const string Origin="https://vrust.invalid/";
    const string Policy="default-src 'none'; script-src 'self' 'unsafe-inline' blob:; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; font-src 'self' data:; base-uri 'none'; form-action 'none'; frame-src 'none'; connect-src 'none'";
    readonly string path=Path.GetFullPath(Environment.GetEnvironmentVariable("VR_FILE"));
    CoreWebView2Controller controller;
    CoreWebView2Environment env;
    protected override bool ShowWithoutActivation { get { return true; } }
    [STAThread]
    static void Main() {
        Application.Run(new LiveHtml {
            FormBorderStyle=FormBorderStyle.None, ShowInTaskbar=false,
            StartPosition=FormStartPosition.Manual, Location=new Point(-30000,-30000),
            ClientSize=new Size(1920,1080)
        });
    }
    static string Mime(string name) {
        switch(Path.GetExtension(name).ToLowerInvariant()){
            case ".css":return "text/css";
            case ".js":case ".mjs":return "text/javascript";
            case ".jpg":case ".jpeg":return "image/jpeg";
            case ".png":return "image/png";
            case ".gif":return "image/gif";
            case ".webp":return "image/webp";
            case ".svg":return "image/svg+xml";
            case ".woff":return "font/woff";
            case ".woff2":return "font/woff2";
            case ".ttf":return "font/ttf";
            case ".mp4":return "video/mp4";
            case ".webm":return "video/webm";
            default:return null;
        }
    }
    void Resource(object sender, CoreWebView2WebResourceRequestedEventArgs e) {
        e.Response=env.CreateWebResourceResponse(null,403,"Blocked","");
        var uri=new Uri(e.Request.Uri);
        if(!uri.AbsoluteUri.StartsWith(Origin,StringComparison.Ordinal) || e.Request.Method!="GET")return;
        try {
            string file=path, type="text/html; charset=utf-8";
            if(uri.AbsolutePath!="/index.html") {
                var parts=Uri.UnescapeDataString(uri.AbsolutePath.Substring(1)).Split('/');
                // Only named asset directories. Never expose a whole Desktop or Downloads.
                if(parts.Length<2 || Array.IndexOf(new[]{"assets","images","js","css","fonts","media","dist",Path.GetFileNameWithoutExtension(path)+"_files"},parts[0])<0)return;
                file=Path.GetDirectoryName(path);
                foreach(string part in parts) {
                    if(part.Length==0 || part.EndsWith(".") || part!=part.Trim() || part.IndexOfAny(Path.GetInvalidFileNameChars())>=0)return;
                    file=Path.Combine(file,part);
                    if((File.GetAttributes(file)&FileAttributes.ReparsePoint)!=0)return;
                }
                type=Mime(file);
                if(type==null)return;
            }
            if(new FileInfo(file).Length>32*1024*1024)return;
            e.Response=env.CreateWebResourceResponse(new MemoryStream(File.ReadAllBytes(file)),200,"OK",
                "Content-Type: "+type+"\r\nContent-Security-Policy: "+Policy+"\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store");
        } catch(IOException) {} catch(UnauthorizedAccessException) {} catch(ArgumentException) {}
    }
    // Acknowledge the WebView's own compositor stream locally. No listening
    // port or connection to another browser. Keep only the newest frame.
    string latest;
    TaskCompletionSource<bool> pendingPaint;
    bool streaming;
    CoreWebView2DevToolsProtocolEventReceiver receiver;
    static int Field(string json,string name){
        int index=json.IndexOf("\""+name+"\"",StringComparison.Ordinal);
        if(index<0) throw new FormatException();
        index=json.IndexOf(':',index)+1;
        while(index<json.Length && Char.IsWhiteSpace(json[index]))index++;
        return index;
    }
    async Task StartStream(CoreWebView2 web){
        try{
            receiver=web.GetDevToolsProtocolEventReceiver("Page.screencastFrame");
            receiver.DevToolsProtocolEventReceived+=async(s,e)=>{
                try {
                    var json=e.ParameterObjectAsJson;
                    int marker=Field(json,"sessionId"), end=marker;
                    while(end<json.Length && Char.IsDigit(json[end]))end++;
                    int id=Int32.Parse(json.Substring(marker,end-marker));
                    latest=json;
                    if(pendingPaint!=null)pendingPaint.TrySetResult(true);
                    await web.CallDevToolsProtocolMethodAsync("Page.screencastFrameAck","{\"sessionId\":"+id+"}");
                }catch(Exception){streaming=false;}
            };
            await web.CallDevToolsProtocolMethodAsync("Page.startScreencast","{\"format\":\"jpeg\",\"quality\":90}");
            streaming=true;
        }catch(Exception){streaming=false;}
    }
    readonly System.Diagnostics.Stopwatch sinceFrame=System.Diagnostics.Stopwatch.StartNew();
    bool sent;
    async Task<byte[]> Capture(CoreWebView2 web,bool navigating){
        if(streaming){
            // A static compositor emits nothing. Keep the pipe responsive to keys
            // without forcing a full GPU readback at every refresh.
            if(latest==null){
                pendingPaint=new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
                await Task.WhenAny(pendingPaint.Task,Task.Delay(navigating?48:20));
                pendingPaint=null;
                if(!navigating && sent && latest==null && sinceFrame.ElapsedMilliseconds<1000)
                    return Array.Empty<byte>();
            }
            string json=latest;
            latest=null;
            if(json!=null){
                try {
                    int start=Field(json,"data")+1;
                    return Convert.FromBase64String(json.Substring(start,json.IndexOf('"',start)-start));
                }catch(FormatException){streaming=false;}
                catch(ArgumentException){streaming=false;}
            }
        }
        // Static documents need a heartbeat even when there is no new paint.
        using(var data=new MemoryStream()){
            await web.CapturePreviewAsync(CoreWebView2CapturePreviewImageFormat.Jpeg,data);
            return data.ToArray();
        }
    }
    protected override async void OnShown(EventArgs args) {
        base.OnShown(args);
        try {
            var options=new CoreWebView2EnvironmentOptions("--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows --mute-audio");
            env=await CoreWebView2Environment.CreateAsync(null,Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"profile"),options);
            controller=await env.CreateCoreWebView2ControllerAsync(Handle);
            controller.ShouldDetectMonitorScaleChanges=false;
            controller.RasterizationScale=1;
            // WinForms clamps top-level windows to the scaled desktop.
            // The offscreen browser has its own fixed pixel contract.
            controller.Bounds=new Rectangle(0,0,1920,1080);
            controller.IsVisible=true;
            var web=controller.CoreWebView2;
            web.IsMuted=true;
            web.Settings.AreDefaultScriptDialogsEnabled=false;
            web.Settings.IsWebMessageEnabled=false;
            web.Settings.AreHostObjectsAllowed=false;
            web.Settings.AreDevToolsEnabled=false;
            web.Settings.AreDefaultContextMenusEnabled=false;
            web.PermissionRequested+=(s,e)=>e.State=CoreWebView2PermissionState.Deny;
            web.NewWindowRequested+=(s,e)=>e.Handled=true;
            web.DownloadStarting+=(s,e)=>e.Cancel=true;
            web.LaunchingExternalUriScheme+=(s,e)=>e.Cancel=true;
            web.AddWebResourceRequestedFilter("*",CoreWebView2WebResourceContext.All);
            web.WebResourceRequested+=Resource;
            await web.AddScriptToExecuteOnDocumentCreatedAsync(File.ReadAllText("live.js"));
            var loaded=new TaskCompletionSource<bool>();
            bool permit=true;
            web.NavigationStarting+=(s,e)=>{
                e.Cancel=!permit || e.Uri!=Origin+"index.html";
                if(!e.Cancel)permit=false;
            };
            web.NavigationCompleted+=(s,e)=>{if(!loaded.Task.IsCompleted)loaded.TrySetResult(e.IsSuccess);};
            web.Navigate(Origin+"index.html");
            if(!await loaded.Task)return;
            await Task.Delay(100);
            await StartStream(web);
            using(var output=new BinaryWriter(Console.OpenStandardOutput()))
            using(var input=new StreamReader(Console.OpenStandardInput())){
                int command;
                while(Int32.TryParse(await input.ReadLineAsync(),out command)){
                    if(command==-4){
                        // Run the original document again, including one-shot JS and canvas intros.
                        // Keep the previous program texture until the replacement is ready.
                        loaded=new TaskCompletionSource<bool>();
                        permit=true;
                        web.Navigate(Origin+"index.html");
                        if(!await loaded.Task)break;
                        latest=null;
                        sent=false;
                        command=-3;
                    }
                    if(command==-3 && streaming && sent && latest==null && sinceFrame.ElapsedMilliseconds>125 && sinceFrame.ElapsedMilliseconds<1000){
                        output.Write(0);output.Write(1);output.Write(0);output.Flush();
                        continue;
                    }
                    string raw=await web.ExecuteScriptAsync("window.__vrustNavigate("+command+")");
                    var state=raw.Trim('[',']').Split(',');
                    int page,total;
                    if(state.Length!=2 || !Int32.TryParse(state[0],out page) || !Int32.TryParse(state[1],out total))break;
                    if(command!=-3)latest=null;
                    var bytes=await Capture(web,command!=-3);
                    if(bytes.Length>0){sent=true;sinceFrame.Restart();}
                    output.Write(page);
                    output.Write(total);
                    output.Write(bytes.Length);
                    output.Write(bytes);
                    output.Flush();
                }
            }
        } catch(Exception e) { Console.Error.WriteLine(e); }
        finally { if(controller!=null)controller.Close(); Close(); }
    }
}
