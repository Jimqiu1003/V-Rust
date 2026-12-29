// Offline OOXML subset. No COM, macro execution, network or extraction of ZIP paths.
using System;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Xml;
using System.Xml.Linq;
using System.Drawing;
using System.Drawing.Imaging;
using System.Drawing.Drawing2D;
using System.Collections.Generic;

partial class Presentation {
    static readonly XNamespace P="http://schemas.openxmlformats.org/presentationml/2006/main",
        A="http://schemas.openxmlformats.org/drawingml/2006/main",
        R="http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    static ZipArchive zip;
    static string dir;
    static int width,height;
    static long renderedBytes;
    static float scale;
    static Dictionary<string,Color> palette = new Dictionary<string,Color>();
    static string Attr(XElement e,XName key,string fallback="") {
        return e==null ? fallback : (string)e.Attribute(key) ?? fallback;
    }
    static int Num(XElement e,string key,int fallback=0) {
        return DrawingNumber(Attr(e,key),fallback);
    }
    // Strict OOXML can write 62.5% where other producers use 62500.
    static int DrawingNumber(string raw,int fallback){
        int n;
        var culture=System.Globalization.CultureInfo.InvariantCulture;
        if(Int32.TryParse(raw,System.Globalization.NumberStyles.Integer,culture,out n))return n;
        decimal pct;
        if(raw.EndsWith("%",StringComparison.Ordinal) &&
           Decimal.TryParse(raw.Substring(0,raw.Length-1),System.Globalization.NumberStyles.AllowDecimalPoint |
               System.Globalization.NumberStyles.AllowLeadingSign,culture,out pct) &&
           pct>=Int32.MinValue/1000m && pct<=Int32.MaxValue/1000m)
            return (int)Math.Round(pct*1000m,MidpointRounding.AwayFromZero);
        return fallback;
    }
    static XElement Child(XElement e,XName key) { return e==null ? null : e.Element(key); }
    static XElement Xml(string name) {
        var item=zip.GetEntry(name);
        if(item==null) return new XElement("missing");
        if(item.Length>16777216) throw new InvalidDataException("Slide XML too large");
        using(var stream=item.Open())
        using(var reader=XmlReader.Create(stream,new XmlReaderSettings {XmlResolver=null,DtdProcessing=DtdProcessing.Prohibit,MaxCharactersInDocument=16777216}))
        {
            var root=XElement.Load(reader);
            // Normalise Strict PresentationML, DrawingML and relationship IDs
            // before traversing the same master/layout/slide cascade.
            if(root.Name.NamespaceName.StartsWith("http://purl.oclc.org/ooxml/",StringComparison.Ordinal)){
                XNamespace strictR="http://purl.oclc.org/ooxml/officeDocument/relationships";
                foreach(var node in root.DescendantsAndSelf()){
                    switch(node.Name.NamespaceName){
                        case "http://purl.oclc.org/ooxml/presentationml/main":node.Name=P+node.Name.LocalName;break;
                        case "http://purl.oclc.org/ooxml/drawingml/main":node.Name=A+node.Name.LocalName;break;
                    }
                    foreach(var attr in node.Attributes().Where(a=>a.Name.Namespace==strictR).ToArray()){
                        node.SetAttributeValue(R+attr.Name.LocalName,attr.Value);
                        attr.Remove();
                    }
                }
            }
            XNamespace mc="http://schemas.openxmlformats.org/markup-compatibility/2006";
            foreach(var alt in root.Descendants(mc+"AlternateContent").Reverse().ToArray()){
                var branch=alt.Element(mc+"Fallback");
                // Preserve compatibility artwork (e.g. WPS fades for ripple),
                // but retain the author's millisecond timing from the modern branch.
                var fallback=branch==null?null:branch.Element(P+"transition");
                if(fallback!=null){
                    var duration=alt.Elements(mc+"Choice").Elements(P+"transition")
                        .Attributes().FirstOrDefault(x=>x.Name.LocalName=="dur");
                    if(duration!=null) fallback.SetAttributeValue(duration.Name,duration.Value);
                }
                if(branch==null || !branch.HasElements)
                    branch=alt.Elements(mc+"Choice").FirstOrDefault(x=>x.Elements().Any(IsDrawable));
                if(branch!=null) alt.ReplaceWith(branch.Nodes().ToArray());
            }
            return root;
        }
    }
    static Dictionary<string,string> Links(string name) {
        var result=new Dictionary<string,string>();
        int pos=name.LastIndexOf('/')+1;
        var rel=Xml(name.Insert(pos,"_rels/")+".rels");
        foreach(var e in rel.Elements()) {
            if(Attr(e,"TargetMode")=="External") continue;
            Uri target;
            if(!Uri.TryCreate(new Uri("https://local/"+name),Attr(e,"Target"),out target) || target.Host!="local") continue;
            result[Attr(e,"Id")]=Uri.UnescapeDataString(target.AbsolutePath.TrimStart('/'));
        }
        return result;
    }
    static XElement colorMap;
    static string themePath;
    static void SelectTheme(string part){
        if(part==themePath)return;
        themePath=part;
        theme=Xml(part);
        palette.Clear();
        foreach(var scheme in theme.Descendants(A+"clrScheme").Take(1))
            foreach(var e in scheme.Elements()) palette[e.Name.LocalName]=Paint(e,Color.Black);
    }
    static int ByteValue(double v){return (int)Math.Round(Math.Max(0,Math.Min(255,v)));}
    static Color Lightness(Color c,double factor,double offset){
        double l=c.GetBrightness(),next=Math.Max(0,Math.Min(1,l*factor+offset));
        double range=Math.Min(l,1-l);
        double ratio=range<1e-7?0:Math.Min(next,1-next)/range;
        Func<byte,int> channel=b=>ByteValue(255*next+(b-255*l)*ratio);
        return Color.FromArgb(channel(c.R),channel(c.G),channel(c.B));
    }
    static Color Paint(XElement fill,Color fallback) {
        if(fill==null) return fallback;
        var c=fill.Elements().FirstOrDefault();
        if(c==null) return fallback;
        string key=Attr(c,"val");
        if(c.Name==A+"prstClr" && (key=="black"||key=="white")) key=key=="black"?"000000":"FFFFFF";
        if(c.Name==A+"schemeClr" && key!="") key=Attr(colorMap,key,key);
        if(key=="tx1") key="dk1";
        if(key=="tx2") key="dk2";
        if(key=="bg2") key="lt2";
        if(key=="bg1") key="lt1";
        Color col;
        if(!palette.TryGetValue(key,out col)){
            if(c.Name==A+"sysClr") key=Attr(c,"lastClr");
            int v;
            if(key.Length!=6 || !Int32.TryParse(key,System.Globalization.NumberStyles.HexNumber,null,out v)) return fallback;
            col=Color.FromArgb(255,Color.FromArgb(v));
        }
        // DrawingML color transforms are ordered. Some WPS drawings contain
        // two alpha elements in clrTo (opaque followed by transparent).
        double opacity=col.A;
        foreach(var transform in c.Elements()){
            double v=Num(transform,"val")/100000.0;
            if(transform.Name==A+"alpha"){opacity=ByteValue(255*v);continue;}
            if(transform.Name==A+"alphaMod"){opacity=ByteValue(opacity*v);continue;}
            if(transform.Name==A+"alphaOff"){opacity=ByteValue(opacity+255*v);continue;}
            if(transform.Name==A+"lumMod"){col=Lightness(col,v,0);continue;}
            if(transform.Name==A+"lumOff"){col=Lightness(col,1,v);continue;}
            if(transform.Name!=A+"shade" && transform.Name!=A+"tint")continue;
            Func<byte,int> apply=b=>Math.Max(0,Math.Min(255,(int)Math.Round(b*v+(transform.Name==A+"tint"?255*(1-v):0))));
            col=Color.FromArgb(apply(col.R),apply(col.G),apply(col.B));
        }
        return Color.FromArgb(ByteValue(opacity),col);
    }
    // WIC downsamples large assets before handing the raster to GDI+.
    static Bitmap lastLarge;
    static string lastPart;
    static Bitmap Raster(Stream buffer,int maxSide,string part){
        if(lastLarge!=null && lastPart==part) return (Bitmap)lastLarge.Clone();
        var decoder=System.Windows.Media.Imaging.BitmapDecoder.Create(buffer,System.Windows.Media.Imaging.BitmapCreateOptions.IgnoreColorProfile,System.Windows.Media.Imaging.BitmapCacheOption.None);
        var frame=decoder.Frames[0];
        long area=(long)frame.PixelWidth*frame.PixelHeight;
        if(area>160000000 || Math.Max(frame.PixelWidth,frame.PixelHeight)>32768) throw new InvalidDataException("Image dimensions exceed decode limit");
        buffer.Position=0;
        if(area<=8000000) return new Bitmap(buffer,true);
        var img=new System.Windows.Media.Imaging.BitmapImage();
        img.BeginInit();
        img.StreamSource=buffer;
        img.CacheOption=System.Windows.Media.Imaging.BitmapCacheOption.OnLoad;
        if(frame.PixelWidth>frame.PixelHeight) img.DecodePixelWidth=maxSide; else img.DecodePixelHeight=maxSide;
        img.EndInit();
        var src=new System.Windows.Media.Imaging.FormatConvertedBitmap(img,System.Windows.Media.PixelFormats.Pbgra32,null,0);
        var bmp=new Bitmap(src.PixelWidth,src.PixelHeight,PixelFormat.Format32bppPArgb);
        var data=bmp.LockBits(new Rectangle(0,0,bmp.Width,bmp.Height),ImageLockMode.WriteOnly,bmp.PixelFormat);
        try{src.CopyPixels(System.Windows.Int32Rect.Empty,data.Scan0,data.Stride*bmp.Height,data.Stride);}
        finally{bmp.UnlockBits(data);}
        if(lastLarge!=null) lastLarge.Dispose();
        lastPart=part;
        lastLarge=bmp;
        return (Bitmap)bmp.Clone();
    }
    static int currentPage;
    static readonly HashSet<int> warned=new HashSet<int>();
    static void Warn(){
        if(!warned.Add(currentPage))return;
        File.WriteAllText(Path.Combine(dir,"partial-"+currentPage),"1");
    }
    static void Picture(Graphics g,XElement shape,Dictionary<string,string> links,RectangleF box) {
        var saved=g.Save();
        try {
            if(shape.Descendants(A+"stretch").Elements(A+"fillRect").Any(f=>f.HasAttributes))
                g.SetClip(box,CombineMode.Intersect);
            PictureCore(g,shape,links,box);
        }
        catch(Exception) { Warn(); }
        finally { g.Restore(saved); }
    }
    static void PictureCore(Graphics g,XElement shape,Dictionary<string,string> links,RectangleF box) {
            string part;
            if(links.TryGetValue(Attr(shape.Descendants(A+"blip").FirstOrDefault(),R+"embed"),out part)){
                var item=zip.GetEntry(part);
                if(item!=null && item.Length>=67108864) throw new InvalidDataException("Embedded image exceeds 64 MiB");
                if(item==null) { Warn(); return; }
                {
                    using(var stream=item.Open())
                    using(var buffer=new MemoryStream()){
                        stream.CopyTo(buffer);
                        buffer.Position=0;
                        using(var img=Raster(buffer,2400,part))
                        using(var attrs=new ImageAttributes()) {
                        attrs.SetWrapMode(WrapMode.TileFlipXY);
                        var change=shape.Descendants(A+"clrChange").FirstOrDefault();
                        if(change!=null){
                            var from=Paint(change.Element(A+"clrFrom"),Color.White);
                            var to=Paint(change.Element(A+"clrTo"),Color.Transparent);
                            if(from.A==255 && to.A==0) attrs.SetColorKey(from,from);
                            else attrs.SetRemapTable(new[]{new ColorMap{OldColor=from,NewColor=to}});
                        }
                        var alpha=shape.Descendants(A+"alphaModFix").FirstOrDefault();
                        var lum=shape.Descendants(A+"lum").FirstOrDefault();
                        // WPS applies a dark veil to click-to-play video posters.
                        // Keep authored levels on normal pictures and on the video itself.
                        bool interactivePoster=shape.Descendants(A+"videoFile").Any()
                            && shape.Descendants(A+"hlinkClick").Any(x=>Attr(x,"action")=="ppaction://media");
                        if(alpha!=null || lum!=null || interactivePoster){
                            float gain=1+Num(lum,"contrast")/100000f;
                            float offset=Num(lum,"bright")/100000f+(1-gain)*0.5f;
                            if(interactivePoster){ gain*=0.8f; offset*=0.8f; }
                            attrs.SetColorMatrix(new ColorMatrix{Matrix00=gain,Matrix11=gain,Matrix22=gain,
                                Matrix40=offset,Matrix41=offset,Matrix42=offset,Matrix33=Num(alpha,"amt",100000)/100000f});
                        }

                        var crop=shape.Descendants(A+"srcRect").FirstOrDefault();
                        // srcRect selects source pixels. stretch/fillRect places
                        // that selection relative to the original shape.
                        var fill=shape.Descendants(A+"stretch").Elements(A+"fillRect").FirstOrDefault();
                        if(fill!=null && fill.HasAttributes){
                            float fl=Num(fill,"l")/100000f, ft=Num(fill,"t")/100000f;
                            float fw=1-fl-Num(fill,"r")/100000f, fh=1-ft-Num(fill,"b")/100000f;
                            if(fw<=0 || fh<=0) return;
                            box=new RectangleF(box.X+box.Width*fl,box.Y+box.Height*ft,box.Width*fw,box.Height*fh);
                        }
                        float l=Num(crop,"l")/100000f, t=Num(crop,"t")/100000f;
                        float w=1-l-Num(crop,"r")/100000f,h=1-t-Num(crop,"b")/100000f;
                        if(w>0 && h>0){
                            float x0=Math.Max(0,l),y0=Math.Max(0,t),x1=Math.Min(1,l+w),y1=Math.Min(1,t+h);
                            if(x1>x0 && y1>y0){
                                var dest=new RectangleF(box.X+(x0-l)*box.Width/w,box.Y+(y0-t)*box.Height/h,(x1-x0)*box.Width/w,(y1-y0)*box.Height/h);
                                var points=new[]{dest.Location,new PointF(dest.Right,dest.Top),new PointF(dest.Left,dest.Bottom)};
                                g.DrawImage(img,points,new RectangleF(x0*img.Width,y0*img.Height,(x1-x0)*img.Width,(y1-y0)*img.Height),GraphicsUnit.Pixel,attrs);
                            }
                        }
                    }}
                }
            }
    }

    // Use package relationships for both template art and picture backgrounds.
    class Template {
        public XElement xml;
        public Dictionary<string,string> links;
        public Template(string path) {
            xml=path==null?new XElement("empty"):Xml(path);
            links=path==null?new Dictionary<string,string>():Links(path);
        }
        public void Decorate(Graphics g) {
            var tree=xml.Descendants(P+"spTree").FirstOrDefault();
            if(tree==null) return;
            var visible=new Dictionary<string,int>();
            foreach(var s in tree.Elements().Where(n=>IsDrawable(n))){
                if(!s.Descendants(P+"ph").Any()) Draw(g,s,links,xml,visible,0,0);
            }
        }
    }
    static Dictionary<string,Template> templates=new Dictionary<string,Template>();
    static Template Parent(Dictionary<string,string> links,string folder) {
        var key=links.Values.FirstOrDefault(n=>n.StartsWith(folder))??"";
        Template value;
        if(!templates.TryGetValue(key,out value)){
            value=new Template(key==""?null:key);
            templates[key]=value;
        }
        return value;
    }
    // Numeric OOXML subpaths use even-odd filling (e.g. film perforations).
    static bool CustomOutline(GraphicsPath path,XElement geometry,RectangleF box){
        int remaining=16384;
        foreach(var part in geometry.Elements(A+"path")){
            int w=Num(part,"w"),h=Num(part,"h");
            if(w<=0 || h<=0)return false;
            PointF last=PointF.Empty;
            bool active=false;
            foreach(var command in part.Elements()){
                if(--remaining<0)return false;
                if(command.Name==A+"close"){path.CloseFigure();active=false;continue;}
                var pts=command.Elements(A+"pt").Take(4).Select(p=>new PointF(
                    box.X+Num(p,"x",Int32.MinValue)*(box.Width/w),
                    box.Y+Num(p,"y",Int32.MinValue)*(box.Height/h))).ToArray();
                if(pts.Any(p=>Math.Abs(p.X)>100000 || Math.Abs(p.Y)>100000))return false;
                if(command.Name==A+"moveTo" && pts.Length==1){path.StartFigure();active=true;}
                else if(!active)return false;
                else if(command.Name==A+"lnTo" && pts.Length==1)path.AddLine(last,pts[0]);
                else if(command.Name==A+"cubicBezTo" && pts.Length==3)path.AddBezier(last,pts[0],pts[1],pts[2]);
                else return false;
                last=pts[pts.Length-1];
            }
        }
        return path.PointCount>0;
    }
    static float Adjustment(XElement props,RectangleF box,string name,int fallback){
        var geometry=Child(props,A+"prstGeom");
        var guide=geometry==null ? null : geometry.Descendants(A+"gd").FirstOrDefault(n=>Attr(n,"name")==name);
        string formula=Attr(guide,"fmla").Trim();
        int amount=formula.StartsWith("val ",StringComparison.Ordinal)
            ? DrawingNumber(formula.Substring(4).Trim(),fallback) : fallback;
        return Math.Min(box.Width,box.Height)*Math.Max(0,Math.Min(50000,amount))/100000f;
    }
    static GraphicsPath Outline(XElement props,RectangleF box){
        var path=new GraphicsPath();
        var geometry=Child(Child(props,A+"custGeom"),A+"pathLst");
        if(geometry!=null){
            if(CustomOutline(path,geometry,box))return path;
            path.Reset();
        }
        var geom=Attr(Child(props,A+"prstGeom"),"prst");
        float x=box.X,y=box.Y,r=box.Right,b=box.Bottom,cx=x+box.Width/2,cy=y+box.Height/2;
        if(geom=="ellipse") path.AddEllipse(box);
        else if(geom=="triangle") path.AddPolygon(new[]{new PointF(cx,y),new PointF(r,b),new PointF(x,b)});
        else if(geom=="diamond") path.AddPolygon(new[]{new PointF(cx,y),new PointF(r,cy),new PointF(cx,b),new PointF(x,cy)});
        else if(geom=="snip2DiagRect"){
            float s=Adjustment(props,box,"adj1",16667),t=Adjustment(props,box,"adj2",0);
            path.AddPolygon(new[]{new PointF(x+s,y),new PointF(r-t,y),new PointF(r,y+t),new PointF(r,b-s),
                                   new PointF(r-s,b),new PointF(x+t,b),new PointF(x,b-t),new PointF(x,y+s)});
        }
        else if(geom=="roundRect"){
            float size=2*Adjustment(props,box,"adj",16667);
            if(size<0.01f)path.AddRectangle(box);
            else {
                path.AddArc(x,y,size,size,180,90); path.AddArc(r-size,y,size,size,270,90);
                path.AddArc(r-size,b-size,size,size,0,90); path.AddArc(x,b-size,size,size,90,90);
                path.CloseFigure();
            }
        }else path.AddRectangle(box);
        return path;
    }
    static Brush FillBrush(XElement props,RectangleF area,Color fallback) {
        var gradient=Child(props,A+"gradFill");
        if(gradient!=null && area.Width>0 && area.Height>0){
            var stops=gradient.Descendants(A+"gs").OrderBy(s=>Num(s,"pos")).ToArray();
            if(stops.Length>=2){
                var angle=Num(gradient.Element(A+"lin"),"ang")/60000f;
                // GDI+ needs explicit endpoints. Extend the first and last
                // colors to the edges instead of stretching the authored ramp.
                var positions=new List<float>();
                var colors=new List<Color>();
                foreach(var stop in stops){
                    float pos=Math.Min(100000,Math.Max(0,Num(stop,"pos")))/100000f;
                    Color color=Paint(stop,fallback);
                    if(positions.Count>0 && positions.Last()==pos){
                        // Coincident stops encode a sharp boundary.
                        if(pos>0 && (positions.Count==1 || positions[positions.Count-2]<pos-0.000005f))
                            positions[positions.Count-1]=pos-0.000005f;
                        else {colors[colors.Count-1]=color;continue;}
                    }
                    positions.Add(pos); colors.Add(color);
                }
                if(positions[0]>0){positions.Insert(0,0); colors.Insert(0,colors[0]);}
                if(positions.Last()<1){positions.Add(1); colors.Add(colors.Last());}
                var radial=gradient.Element(A+"path");
                if(radial!=null && (Attr(radial,"path")=="circle" || Attr(Child(props,A+"prstGeom"),"prst")=="ellipse")){
                    using(var path=new GraphicsPath()){
                        path.AddEllipse(area);
                        var fade=new PathGradientBrush(path);
                        // DrawingML measures outwards from the focus, GDI+ from the perimeter.
                        var focus=radial.Element(A+"fillToRect");
                        fade.CenterPoint=new PointF(area.Left+area.Width*(1+(Num(focus,"l")-Num(focus,"r"))/100000f)*0.5f,
                                                    area.Top+area.Height*(1+(Num(focus,"t")-Num(focus,"b"))/100000f)*0.5f);
                        colors.Reverse();positions.Reverse();
                        fade.InterpolationColors=new ColorBlend {Colors=colors.ToArray(),Positions=positions.Select(v=>1-v).ToArray()};
                        return fade;
                    }
                }
                var brush=new LinearGradientBrush(area,colors.First(),colors.Last(),angle,
                    Num(gradient.Element(A+"lin"),"scaled")==1);
                brush.InterpolationColors=new ColorBlend {Colors=colors.ToArray(),Positions=positions.ToArray()};
                return brush;
            }
        }
        return new SolidBrush(Paint(Child(props,A+"solidFill"),fallback));
    }
    static bool IsDrawable(XElement n){
        return n.Name==P+"sp"||n.Name==P+"pic"||n.Name==P+"grpSp"||n.Name==P+"cxnSp"||n.Name==P+"graphicFrame";
    }
    static XElement masterSlide;
    static string PlaceholderKind(XElement ph){
        string kind=Attr(ph,"type","obj");
        return kind=="ctrTitle"?"title":kind=="obj"||kind=="subTitle"?"body":kind;
    }
    static XElement Placeholder(XElement tree,XElement ph,bool master){
        if(tree==null || ph==null) return null;
        var all=tree.Descendants(P+"ph").Where(t=>t.Ancestors(P+"sp").Any());
        var match=master ? all.Where(t=>PlaceholderKind(t)==PlaceholderKind(ph)) :
            all.Where(t=>Attr(t,"idx","0")==Attr(ph,"idx","0"));
        var found=match.OrderByDescending(t=>PlaceholderKind(t)==PlaceholderKind(ph)).FirstOrDefault();
        return found==null?null:found.Ancestors(P+"sp").First();
    }
    // Inherit only unset fields, never example text or picture references.
    static XElement Cascade(XElement local,XElement parent){
        if(local==null || parent==null) return local??parent;
        var merged=new XElement(local);
        foreach(var attr in parent.Attributes())
            if(merged.Attribute(attr.Name)==null)merged.SetAttributeValue(attr.Name,attr.Value);
        foreach(var e in parent.Elements()){
            var current=merged.Element(e.Name);
            if(current==null)merged.Add(new XElement(e));
            else if(e.Name==A+"defRPr" || e.Name.LocalName.EndsWith("pPr") || e.Name==A+"defPPr")
                current.ReplaceWith(Cascade(current,e));
        }
        return merged;
    }
    // Work in device pixels so group scaling changes geometry but not point-based effects.
    static void BlurAlpha(byte[] src,byte[] dst,int w,int h,int radius,bool horizontal){
        int count=horizontal?h:w,span=horizontal?w:h,stride=horizontal?1:w;
        for(int i=0;i<count;i++){
            int pos=horizontal?i*w:i,sum=0;
            for(int k=-radius;k<span;k++){
                if(k+radius<span) sum+=src[pos+(k+radius)*stride];
                if(k>radius) sum-=src[pos+(k-radius-1)*stride];
                if(k>=0) dst[pos+k*stride]=(byte)((sum+radius)/(2*radius+1));
            }
        }
    }
    // Measure the inward distance from transparent pixels in two linear passes.
    // A soft edge feathers the original alpha without leaking the fill outside.
    static void Feather(byte[] rgba,byte[] mask,int w,int h,int radius){
        int limit=radius*3;
        var dist=new ushort[mask.Length];
        for(int i=0;i<mask.Length;i++){
            if(mask[i]==0)continue;
            int d=limit;
            if(i%w!=0)d=Math.Min(d,dist[i-1]+3);
            if(i>=w){
                d=Math.Min(d,dist[i-w]+3);
                if(i%w!=0)d=Math.Min(d,dist[i-w-1]+4);
                if(i%w!=w-1)d=Math.Min(d,dist[i-w+1]+4);
            }
            dist[i]=(ushort)d;
        }
        for(int i=mask.Length-1;i>=0;i--){
            if(mask[i]==0)continue;
            int d=dist[i];
            if(i%w!=w-1)d=Math.Min(d,dist[i+1]+3);
            if(i<mask.Length-w){
                d=Math.Min(d,dist[i+w]+3);
                if(i%w!=0)d=Math.Min(d,dist[i+w-1]+4);
                if(i%w!=w-1)d=Math.Min(d,dist[i+w+1]+4);
            }
            dist[i]=(ushort)d;
            if(d>=limit)continue;
            float t=(d-1.5f)/limit;
            mask[i]=rgba[4*i+3]=(byte)ByteValue(mask[i]*t*t*(3-2*t));
        }
    }
    static void CompositeEffects(Graphics g,Bitmap image,int x,int y,XElement shadow,XElement mirror,int feather){
        int w=image.Width,h=image.Height;
        var bounds=new Rectangle(0,0,w,h);
        byte[] rgba=new byte[w*h*4];
        var bits=image.LockBits(bounds,ImageLockMode.ReadOnly,PixelFormat.Format32bppArgb);
        try{ System.Runtime.InteropServices.Marshal.Copy(bits.Scan0,rgba,0,rgba.Length); }
        finally {image.UnlockBits(bits);}
        int top=h,bottom=-1;
        var mask=new byte[w*h];
        for(int i=0;i<mask.Length;i++){
            mask[i]=rgba[4*i+3];
            if(mask[i]>0){top=Math.Min(top,i/w);bottom=i/w;}
        }
        if(bottom<top)return;
        if(feather>0){
            Feather(rgba,mask,w,h,feather);
            WritePixels(image,bounds,rgba);
        }
        g.ResetTransform();
        if(shadow==null && mirror==null){g.DrawImageUnscaled(image,x,y);return;}
        using(var effect=new Bitmap(w,h,PixelFormat.Format32bppArgb)){
            var buffer=new byte[rgba.Length];
            if(mirror!=null){
                float from=Num(mirror,"stA",100000)/100000f,to=Num(mirror,"endA")/100000f;
                float start=Num(mirror,"stPos")/100000f,stop=Num(mirror,"endPos",100000)/100000f;
                double direction=Num(mirror,"dir",5400000)*Math.PI/10800000;
                double distance=Num(mirror,"dist")*scale;
                int gap=(int)Math.Round(distance*Math.Sin(direction));
                int shift=(int)Math.Round(distance*Math.Cos(direction));
                // Leave room above the reflected image to blur its leading edge.
                int blur=Math.Min(32,(int)Math.Round(Math.Max(0,Num(mirror,"blurRad")*scale)*0.6));
                int pad=Math.Min(blur,h-1-(bottom-top));
                for(int row=0;row<=bottom-top;row++){
                    float pct=row/(float)(bottom-top+1);
                    if(pct>stop)break;
                    float alpha=from+(to-from)*Math.Max(0,pct-start)/Math.Max(0.00001f,stop-start);
                    int source=(bottom-row)*w*4;
                    int target=(row+pad)*w*4;
                    Buffer.BlockCopy(rgba,source,buffer,target,w*4);
                    for(int j=0;j<w;j++)buffer[target+j*4+3]=(byte)ByteValue(rgba[source+j*4+3]*alpha);
                }
                if(blur>0){
                    // Filter premultiplied components to avoid dark/colored halos.
                    var channel=new byte[w*h];var tmp=new byte[w*h];
                    for(int c=0;c<4;c++){
                        for(int i=0;i<channel.Length;i++)
                            channel[i]=c==3?buffer[4*i+3]:(byte)((buffer[4*i+c]*buffer[4*i+3]+127)/255);
                        BlurAlpha(channel,tmp,w,h,blur,true);
                        BlurAlpha(tmp,channel,w,h,blur,false);
                        for(int i=0;i<channel.Length;i++)buffer[4*i+c]=channel[i];
                    }
                    for(int i=0;i<buffer.Length;i+=4){
                        int a=buffer[i+3];
                        if(a>0 && a<255)for(int c=0;c<3;c++)
                            buffer[i+c]=(byte)Math.Min(255,(buffer[i+c]*255+a/2)/a);
                    }
                }
                WritePixels(effect,bounds,buffer);
                g.DrawImageUnscaled(effect,x+shift,y+bottom+1+gap-pad);
            }
            if(shadow!=null){
                double angle=Num(shadow,"dir")*Math.PI/10800000;
                double distance=Num(shadow,"dist")*scale;
                int radius=Math.Min(64,(int)Math.Round(Num(shadow,"blurRad")*scale*0.45));
                Color color=Paint(shadow,Color.Black);
                if(radius>0){
                    var tmp=new byte[mask.Length];
                    for(int n=0;n<2;n++){
                        BlurAlpha(mask,tmp,w,h,radius,true);
                        BlurAlpha(tmp,mask,w,h,radius,false);
                    }
                }
                for(int i=0;i<mask.Length;i++){
                    buffer[4*i]=color.B;buffer[4*i+1]=color.G;buffer[4*i+2]=color.R;
                    buffer[4*i+3]=(byte)((mask[i]*color.A+127)/255);
                }
                WritePixels(effect,bounds,buffer);
                g.DrawImage(effect,new Rectangle(x+(int)Math.Round(distance*Math.Cos(angle)),y+(int)Math.Round(distance*Math.Sin(angle)),w,h),bounds,GraphicsUnit.Pixel);
            }
        }
        g.DrawImage(image,new Rectangle(x,y,w,h),bounds,GraphicsUnit.Pixel);
    }
    static void WritePixels(Bitmap bitmap,Rectangle bounds,byte[] bytes){
        var bits=bitmap.LockBits(bounds,ImageLockMode.WriteOnly,PixelFormat.Format32bppArgb);
        try{System.Runtime.InteropServices.Marshal.Copy(bytes,0,bits.Scan0,bytes.Length);}
        finally{bitmap.UnlockBits(bits);}
    }
    static bool DrawWithEffects(Graphics g,XElement shape,Action<Graphics> render){
        var props=shape.Element(P+"spPr");
        if(props==null)return false;
        var shadow=shape.Descendants(A+"outerShdw").FirstOrDefault();
        var mirror=shape.Descendants(A+"reflection").FirstOrDefault();
        int feather=Math.Min(256,(int)Math.Round(Math.Max(0,Num(Child(Child(props,A+"effectLst"),A+"softEdge"),"rad")*scale)));
        if(shadow==null && mirror==null && feather==0)return false;
        var xf=props.Element(A+"xfrm");
        var off=Child(xf,A+"off");var ext=Child(xf,A+"ext");
        if(off==null || ext==null)return false;
        float l=Num(off,"x")*scale,t=Num(off,"y")*scale,r=l+Num(ext,"cx")*scale,b=t+Num(ext,"cy")*scale;
        var corners=new[]{new PointF(l,t),new PointF(r,t),new PointF(l,b),new PointF(r,b)};
        using(var transform=g.Transform){
            if(Num(xf,"rot")!=0)using(var turn=new Matrix()){
                turn.RotateAt(Num(xf,"rot")/60000f,new PointF((l+r)*0.5f,(t+b)*0.5f));
                turn.TransformPoints(corners);
            }
            transform.TransformPoints(corners);
            int padding=32+(int)Math.Min(128,Math.Max(0,Num(shadow,"blurRad")*scale));
            float left=corners.Min(p=>p.X),upper=corners.Min(p=>p.Y);
            int x=(int)Math.Floor(left)-padding,y=(int)Math.Floor(upper)-padding;
            int w=(int)Math.Ceiling(corners.Max(p=>p.X)-left)+padding*2;
            int h=(int)Math.Ceiling(corners.Max(p=>p.Y)-upper)+padding*2;
            if(w<1 || h<1 || w>4800 || h>4800 || w*h>6000000)return false;
            using(var image=new Bitmap(w,h,PixelFormat.Format32bppArgb)){
                using(var canvas=Graphics.FromImage(image)){
                    Quality(canvas);
                    transform.Translate(-x,-y,MatrixOrder.Append);
                    canvas.Transform=transform;
                    render(canvas);
                }
                CompositeEffects(g,image,x,y,shadow,mirror,feather);
            }
        }
        return true;
    }
    static void Draw(Graphics g,XElement shape,Dictionary<string,string> links,XElement layout,Dictionary<string,int> show,int step,int depth,int onlyFirst=-1,int onlyLast=-1) {
        var state=g.Save();
        try {
            var id=Attr(shape.Descendants(P+"cNvPr").FirstOrDefault(),"id");
            int dx,dy;
            if(show.TryGetValue(id+":x",out dx)&&show.TryGetValue(id+":y",out dy))g.TranslateTransform(dx,dy);
            Action<Graphics> render=canvas=>DrawCore(canvas,shape,links,layout,show,step,depth,onlyFirst,onlyLast);
            if(!DrawWithEffects(g,shape,render))render(g);
        }
        catch(Exception) { Warn(); }
        finally { g.Restore(state); }
    }
    static void DrawCore(Graphics g,XElement shape,Dictionary<string,string> links,XElement layout,Dictionary<string,int> show,int step,int depth,int onlyFirst=-1,int onlyLast=-1) {
        if(depth>16) { Warn(); return; }
        var id=Attr(shape.Descendants(P+"cNvPr").FirstOrDefault(),"id");
        int start;
        if(show.TryGetValue(id,out start) && start!=0) return;
        if(Num(shape.Descendants(P+"cNvPr").FirstOrDefault(),"hidden")==1)return;
        var props=shape.Element(P+"spPr") ?? shape.Element(P+"grpSpPr");
        var xf=Child(props,A+"xfrm")??shape.Element(P+"xfrm");
        var ph=shape.Elements().Where(e=>e.Name.LocalName.StartsWith("nv")).Descendants(P+"ph").FirstOrDefault();
        XElement inherited=null;
        if(ph!=null) {
            var template=Placeholder(layout,ph,false);
            if(template!=null)ph=Cascade(ph,template.Descendants(P+"ph").FirstOrDefault());
            var master=Placeholder(masterSlide,ph,true);
            xf=Cascade(xf,Cascade(Child(Child(template,P+"spPr"),A+"xfrm"),Child(Child(master,P+"spPr"),A+"xfrm")));
            var tb=Child(template,P+"txBody");var mb=Child(master,P+"txBody");
            inherited=new XElement(P+"txBody",Cascade(Child(tb,A+"bodyPr"),Child(mb,A+"bodyPr")),
                Cascade(Child(tb,A+"lstStyle"),Child(mb,A+"lstStyle")));
        }
        if(xf==null && ph!=null) {
            bool title=Attr(ph,"type").ToLowerInvariant().Contains("title");
            xf=new XElement(A+"xfrm",
                new XElement(A+"off",new XAttribute("x",(int)(width*0.05/scale)),new XAttribute("y",(int)(height*(title?0.04:0.23)/scale))),
                new XElement(A+"ext",new XAttribute("cx",(int)(width*0.9/scale)),new XAttribute("cy",(int)(height*(title?0.17:0.7)/scale))));
        }
        if(xf==null) return;
        var off=xf.Element(A+"off"); var ext=xf.Element(A+"ext");
        var box=new RectangleF(Num(off,"x")*scale,Num(off,"y")*scale,Num(ext,"cx")*scale,Num(ext,"cy")*scale);

        bool flipH=Attr(xf,"flipH")=="true"||Num(xf,"flipH")==1;
        bool flipV=Attr(xf,"flipV")=="true"||Num(xf,"flipV")==1;
        if(Num(xf,"rot")!=0 || flipH || flipV){
            float x=box.X+box.Width/2,y=box.Y+box.Height/2;
            g.TranslateTransform(x,y);
            g.RotateTransform(Num(xf,"rot")/60000f);
            g.ScaleTransform(flipH?-1:1,flipV?-1:1);
            g.TranslateTransform(-x,-y);
        }
        if(shape.Name==P+"grpSp") {
            var origin=xf.Element(A+"chOff"); var span=xf.Element(A+"chExt");
            g.TranslateTransform(box.X,box.Y);
            g.ScaleTransform(Num(ext,"cx")/(float)Math.Max(1,Num(span,"cx")),Num(ext,"cy")/(float)Math.Max(1,Num(span,"cy")));
            g.TranslateTransform(-Num(origin,"x")*scale,-Num(origin,"y")*scale);
            foreach(var node in shape.Elements().Where(n=>IsDrawable(n)))
                Draw(g,node,links,layout,show,step,depth+1);
        } else if(shape.Name==P+"graphicFrame"){
            var table=shape.Descendants(A+"tbl").FirstOrDefault();
            if(table!=null) Table(g,table,box);
            else {
                // Embedded OLE objects may supply a portable preview, never activate them.
                var preview=shape.Descendants(P+"pic").FirstOrDefault();
                if(preview!=null) Picture(g,preview,links,box);
                else Warn();
            }
        } else if(shape.Name==P+"cxnSp"){
            var line=Child(props,A+"ln");
            if(Child(line,A+"noFill")!=null)return;
            var area=new RectangleF(box.X,box.Y,Math.Max(1,box.Width),Math.Max(1,box.Height));
            using(var brush=FillBrush(line,area,Color.Black))
            using(var pen=new Pen(brush,Math.Max(1,Num(line,"w")*scale))){
                if(Attr(line,"cap")=="rnd")pen.StartCap=pen.EndCap=LineCap.Round;
                g.DrawLine(pen,box.Left,box.Top,box.Right,box.Bottom);
            }
        } else if(shape.Name==P+"pic") {
            if(box.Width>0 && box.Height>0){
                using(var outline=Outline(props,box)){
                    var state=g.Save();
                    g.SetClip(outline,CombineMode.Intersect);
                    Picture(g,shape,links,box);
                    g.Restore(state);
                    var line=Child(props,A+"ln");
                    if(Num(line,"w")>0 && Child(line,A+"noFill")==null){
                        using(var brush=FillBrush(line,box,Color.Transparent))
                        using(var pen=new Pen(brush,Num(line,"w")*scale))g.DrawPath(pen,outline);
                    }
                }
            }
        } else if(shape.Name==P+"sp" && props!=null) {

            var style=shape.Element(P+"style");
            var fallback=props.Element(A+"noFill")==null ? Paint(Child(style,A+"fillRef"),Color.Transparent) : Color.Transparent;

            var ln=props.Element(A+"ln");
            if(onlyFirst<0 && box.Width>0 && box.Height>0)
            using(var outline=Outline(props,box))
            using(var b=FillBrush(props,box,fallback))
            using(var stroke=FillBrush(ln,box,Color.Transparent))
            using(var pen=new Pen(stroke,Math.Max(1,Num(ln,"w")*scale))){
                if(props.Element(A+"blipFill")!=null){
                    var state=g.Save();
                    g.SetClip(outline,CombineMode.Intersect);
                    Picture(g,props,links,box);
                    g.Restore(state);
                }else g.FillPath(b,outline);
                g.DrawPath(pen,outline);
            }
            var body=shape.Element(P+"txBody");
            // Group coordinates can be in arbitrary units. Insets and type
            // sizes remain physical measures, even inside nested groups.
            if(body!=null && depth>0){
                using(var matrix=g.Transform){
                    var m=matrix.Elements;
                    float sx=(float)Math.Sqrt(m[0]*m[0]+m[1]*m[1]);
                    float sy=(float)Math.Sqrt(m[2]*m[2]+m[3]*m[3]);
                    if(sx>0 && sy>0){
                        g.TranslateTransform(box.X,box.Y);
                        g.ScaleTransform(1/sx,1/sy);
                        box=new RectangleF(0,0,box.Width*sx,box.Height*sy);
                    }
                }
            }
            if(body!=null){
                // Shape text rectangles precede the authored body insets.
                var geometry=Attr(Child(props,A+"prstGeom"),"prst");
                if(geometry=="snip2DiagRect"){
                    float inset=Math.Max(Adjustment(props,box,"adj1",16667),Adjustment(props,box,"adj2",0))/2;
                    box.Inflate(-inset,-inset);
                }else if(geometry=="roundRect"){
                    float inset=Adjustment(props,box,"adj",16667)*0.2928932f;
                    box.Inflate(-inset,-inset);
                }
                Text(g,body,box,Attr(ph,"type").ToLowerInvariant().Contains("title"),inherited,null,i=>onlyFirst>=0?(i>=onlyFirst && i<=onlyLast):(!show.ContainsKey(id+":"+i)||show[id+":"+i]==0));
            }
        }

    }
    partial class Page {
        public string path;
        public List<string> effects=new List<string>();
        // Keep the visibility timeline independent of page and click numbers.

        readonly List<Change> changes=new List<Change>();
        readonly Dictionary<string,int> initial=new Dictionary<string,int>();
        static string Cue(string effect,int ms,bool automatic,int spokes=1){
            return String.Join(":",effect,Math.Min(10000,Math.Max(16,ms)),automatic?1:0,Math.Min(32,Math.Max(1,spokes)));
        }
        public void Flatten() {
            changes.Clear();
            initial.Clear();
            effects.Clear();
            effects.Add(Cue("cut",16,false));
            Warn();
        }
        public Page(string name,int index) {
            currentPage=index;
            path=name;
            var slide=Xml(path);
            var transition=slide.Descendants(P+"transition").FirstOrDefault();
            var kind=transition==null ? null : transition.Elements().FirstOrDefault();
            var duration=transition==null ? null : transition.Attributes().FirstOrDefault(a=>a.Name.LocalName=="dur");
            int ms;
            if(!Int32.TryParse((string)duration,out ms)) ms=Attr(transition,"spd")=="slow"?1000:Attr(transition,"spd")=="med"?750:450;
            string transitionFx=kind==null?"cut":Effect(kind.Name.LocalName,Attr(kind,"dir",Attr(kind,"orient")));
            if(kind!=null && kind.Name.LocalName=="split"){
                bool horizontal=Attr(kind,"orient")=="horz";
                transitionFx=Attr(kind,"dir")=="in"?(horizontal?"closey":"closex"):(horizontal?"barny":"barnx");
            }
            effects.Add(Cue(transitionFx,ms,false,Num(kind,"spokes",1)));
            foreach(var n in slide.Descendants(P+"cTn").Where(t=>Attr(t,"presetClass")=="entr"||Attr(t,"presetClass")=="exit"||Attr(t,"presetClass")=="path")){
                try { AddEffect(n); }
                catch(InvalidDataException) { Flatten(); break; }
                if(effects.Count>256) { Flatten(); break; }
            }

        }
        static string Effect(string kind,string dir) {
            string key=kind.ToLowerInvariant();
            if(key=="checker" || key.StartsWith("checkerboard"))return dir=="vert"||key.Contains("vertical")?"checky":"checkx";
            if(key.StartsWith("randombar"))return dir=="vert"||key.Contains("vertical")?"randombarsy":"randombarsx";
            if(key=="diamond"||key=="circle"||key=="plus"||key=="wedge")return key;
            if(key=="box" || key.StartsWith("box("))return dir=="in"||key.Contains("(in)")?"boxin":"boxout";
            if(key=="strips" || key.StartsWith("strips(")){
                if(dir=="lu"||key.Contains("upleft"))return "stripsupleft";
                if(dir=="ru"||key.Contains("upright"))return "stripsupright";
                if(dir=="rd"||key.Contains("downright"))return "stripsdownright";
                return "stripsdownleft";
            }
            if(key=="comb")return dir=="vert"?"combvertical":"comb";
            if(key.StartsWith("blinds")) return dir=="vert"||key.Contains("vertical")?"vertical":"horizontal";
            if(key.StartsWith("barn")||key=="split") return dir=="horz"||key.Contains("horizontal")?"barny":"barnx";
            if(key.StartsWith("wipe")) return dir=="u"||key.Contains("up")?"wipeup":dir=="l"||key.Contains("left")?"wipeleft":dir=="r"||key.Contains("right")?"wiperight":"wipedown";
            if(key.StartsWith("wheel"))return "wheel";
            if(key=="newsflash")return "spin";
            if(key=="dissolve") return "dissolve";
            if(key=="push" || key=="cover" || key=="pull") return key+(dir=="r"?"right":dir=="u"?"up":dir=="d"?"down":"left");
            return key=="fade"?"fade":"cut";
        }
        public void Render(int index) {
            currentPage=index;
            var slide=Xml(path);
            var links=Links(path);
            var layout=Parent(links,"ppt/slideLayouts/");
            var master=Parent(layout.links,"ppt/slideMasters/");
            colorMap=slide.Descendants(A+"overrideClrMapping").FirstOrDefault()??layout.xml.Descendants(A+"overrideClrMapping").FirstOrDefault()??master.xml.Element(P+"clrMap");
            SelectTheme(master.links.Values.FirstOrDefault(s=>s.StartsWith("ppt/theme/theme"))??"ppt/theme/theme1.xml");
            masterSlide=master.xml;
            masterStyles=master.xml.Element(P+"txStyles");
            var tree=slide.Descendants(P+"spTree").First();
            var backgroundLinks=links;
            var bg=slide.Descendants(P+"bgPr").FirstOrDefault();
            if(bg==null){bg=layout.xml.Descendants(P+"bgPr").FirstOrDefault();backgroundLinks=layout.links;}
            if(bg==null){bg=master.xml.Descendants(P+"bgPr").FirstOrDefault();backgroundLinks=master.links;}
            using(var bitmap=new Bitmap(width,height,PixelFormat.Format24bppRgb))
            using(var g=Graphics.FromImage(bitmap)){
                Quality(g);
                var show=new Dictionary<string,int>(initial);
                for(int step=0;step<effects.Count;step++){
                    foreach(var change in changes.Where(c=>c.step==step))
                        foreach(string key in change.Keys()) show[key]=change.visible?0:1;
                    g.Clear(Paint(Child(bg,A+"solidFill"),Color.White));
                    try { if(Child(bg,A+"gradFill")!=null){
                        var canvas=new RectangleF(0,0,width,height);
                        using(var brush=FillBrush(bg,canvas,Color.White)) g.FillRectangle(brush,canvas);
                    }
                    } catch(ArgumentException) { Warn(); }
                    if(Child(bg,A+"blipFill")!=null) Picture(g,bg,backgroundLinks,new RectangleF(0,0,width,height));
                    if(Attr(slide,"showMasterSp")!="0"){
                        if(Attr(layout.xml,"showMasterSp")!="0") master.Decorate(g);
                        layout.Decorate(g);
                    }
                    var file=Path.Combine(dir,index+(step==0?"":"-"+step)+".png");
                    if(step>0) {
                        try { Layers(file,step,tree,links,layout.xml,show,bitmap); }
                        catch(Exception) { Warn(); }
                    }
                    foreach(var move in changes.Where(c=>c.step==step && c.route!=null)){
                        var end=move.route.Last();
                        int dx,dy;
                        show.TryGetValue(move.id+":x",out dx);
                        show.TryGetValue(move.id+":y",out dy);
                        show[move.id+":x"]=dx+(int)Math.Round(end.X);
                        show[move.id+":y"]=dy+(int)Math.Round(end.Y);
                    }
                    foreach(var shape in tree.Elements().Where(IsDrawable))
                        Draw(g,shape,links,layout.xml,show,step,0);
                    bitmap.Save(file+".tmp",ImageFormat.Png);
                    File.Move(file+".tmp",file);
                    renderedBytes+=new FileInfo(file).Length;
                    if(renderedBytes>2147483648L) throw new InvalidDataException("Rendered slides exceed 2 GiB");
                    if(index==0 && step==0) File.Move(Path.Combine(dir,"count.tmp"),Path.Combine(dir,"count"));
                }
            }
        }
    }
    // Load framework dependencies while the operator selects a file.
    // No presentation is opened until the parent sends its UTF-8 path.
    static void WarmUp() {
        using(var image=new Bitmap(8,8))
        using(var g=Graphics.FromImage(image)){
            Text(g,XElement.Parse("<body xmlns:a='"+A+"'><a:p><a:r><a:t>A</a:t></a:r></a:p></body>"),new RectangleF(0,0,8,8),false);
        }
        var flags=System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Public|System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.Instance|System.Reflection.BindingFlags.DeclaredOnly;
        foreach(var type in new[]{typeof(Presentation),typeof(Page),typeof(Template)})
            foreach(var method in type.GetMethods(flags))
                if(!method.ContainsGenericParameters) System.Runtime.CompilerServices.RuntimeHelpers.PrepareMethod(method.MethodHandle);
    }
    static int Main() {
        try{
            dir=Environment.GetEnvironmentVariable("VR_DIR");
            string path=Environment.GetEnvironmentVariable("VR_FILE");
            if(Environment.GetEnvironmentVariable("VR_STANDBY")=="1"){
                WarmUp();
                using(var input=new StreamReader(Console.OpenStandardInput(),System.Text.Encoding.UTF8)) path=input.ReadLine();
                if(String.IsNullOrEmpty(path)) return 0;
            }
            using(var source=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete))
            using(zip=new ZipArchive(source,ZipArchiveMode.Read)){
                if(zip.GetEntry("ppt/presentation.xml")==null)
                    throw new InvalidDataException("Unsupported presentation package. Export to PPTX or PDF.");
                var pres=Xml("ppt/presentation.xml");
                var sz=pres.Element(P+"sldSz");
                int w=Num(sz,"cx"),h=Num(sz,"cy");
                if(w<100000 || h<100000) throw new InvalidDataException("Invalid slide dimensions");
                scale=1600f/Math.Max(w,h);
                width=(int)Math.Round(w*scale);height=(int)Math.Round(h*scale);
                defaults=pres.Element(P+"defaultTextStyle");
                var links=Links("ppt/presentation.xml");
                var slides=pres.Element(P+"sldIdLst").Elements(P+"sldId").Select(s=>links[Attr(s,R+"id")]).ToArray();
                if(slides.Length==0 || slides.Length>10000) throw new InvalidDataException("Invalid slide count");
                int remaining=10000-slides.Length;
                var pages=slides.Select((s,i)=>{
                    var page=new Page(s,i);
                    if(page.effects.Count-1>remaining)page.Flatten();
                    remaining-=page.effects.Count-1;
                    return page;
                }).ToArray();
                File.WriteAllLines(Path.Combine(dir,"effects"),pages.Select(p=>String.Join(",",p.effects)));
                File.WriteAllText(Path.Combine(dir,"count.tmp"),pages.Length.ToString());
                for(int i=0;i<pages.Length;i++) pages[i].Render(i);
            }
            return 0;
        }catch(Exception ex){Console.Error.WriteLine(ex.Message);return 1;}
    }
}
