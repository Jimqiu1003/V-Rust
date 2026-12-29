using System;
using System.Linq;
using System.IO;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Collections.Generic;
using System.Xml.Linq;

partial class Presentation {
    static void Quality(Graphics g) {
        g.SmoothingMode=SmoothingMode.AntiAlias;
        g.InterpolationMode=InterpolationMode.HighQualityBicubic;
        g.PixelOffsetMode=PixelOffsetMode.Half;
        g.TextRenderingHint=System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
    }
    partial class Page {
        class Change {
            public string id,fx;
            public int step,ms,delay,first,last;
            public bool visible;
            public PointF[] route;
            public int accel,decel;
            public IEnumerable<string> Keys(){
                if(first<0) yield return id;
                else for(int i=first;i<=last;i++) yield return id+":"+i;
            }
        }
        // OOXML straight and cubic movement coordinates are fractions of slide size.
        static PointF[] Route(XElement n){
            string path=Attr(n.Descendants(P+"animMotion").FirstOrDefault(),"path");
            if(path.Length==0 || path.Length>8192)return null;
            string[] parts=path.Split(new[]{' ',',','\t','\n','\r'},StringSplitOptions.RemoveEmptyEntries);
            int i=0;
            Func<float> scalar=()=>{
                float v;
                if(i>=parts.Length || !Single.TryParse(parts[i++],System.Globalization.NumberStyles.Float,System.Globalization.CultureInfo.InvariantCulture,out v)||Single.IsNaN(v)||Math.Abs(v)>16)
                    throw new FormatException();
                return v;
            };
            Func<PointF> point=()=>new PointF(scalar()*width,scalar()*height);
            try{
                using(var line=new GraphicsPath()){
                    if(parts.Length<6||parts[i++]!="M")return null;
                    var current=point();
                    while(i<parts.Length){
                        string cmd=parts[i++];
                        if(cmd=="E")break;
                        if(cmd=="L"){var end=point();line.AddLine(current,end);current=end;}
                        else if(cmd=="C"){var a=point();var b=point();var end=point();line.AddBezier(current,a,b,end);current=end;}
                        else if(cmd=="Z")line.CloseFigure();
                        else return null;
                    }
                    if(line.PointCount<2)return null;
                    line.Flatten(null,0.8f);
                    if(line.PointCount>2048)return null;
                    var points=line.PathPoints;
                    if((line.PathTypes.Last()&128)!=0)points=points.Concat(new[]{points[0]}).ToArray();
                    return points;
                }
            }catch(FormatException){return null;}
        }
        void AddEffect(XElement n) {
            var target=n.Descendants(P+"spTgt").FirstOrDefault();
            string id=Attr(target,"spid");
            if(id=="" || n.Ancestors(P+"cTn").Any(t=>Attr(t,"nodeType")=="interactiveSeq")) return;
            var range=target.Descendants(P+"pRg").FirstOrDefault();
            int first=Num(range,"st",-1),last=Num(range,"end",first);
            if(first < -1 || last<first || last>4095) return;
            string trigger=Attr(n,"nodeType");
            int preset=Num(n,"presetID"),subtype=Num(n,"presetSubtype");
            var anim=n.Descendants(P+"animEffect").FirstOrDefault();
            string filter=Attr(anim,"filter");
            string fx=preset==2?(subtype==8?"left":subtype==2?"right":subtype==1?"top":"bottom"):
                preset==3?(subtype==5?"vertical":"horizontal"):preset==9?"dissolve":
                preset==49?"spin":preset==10?"fade":preset==23?"zoom":Effect(filter,"");
            bool move=Attr(n,"presetClass")=="path";
            if(preset==2){
                if(subtype==3)fx="northeast";
                if(subtype==6)fx="southeast";
                if(subtype==9)fx="northwest";
                if(subtype==12)fx="southwest";
            }
            PointF[] route=move?Route(n):null;
            if(move && route==null) return;
            if(move)fx="move";
            int time=n.DescendantsAndSelf(P+"cTn").Select(t=>Num(t,"dur")).Max();
            var start=Child(n,P+"stCondLst");
            int delay=Num(Child(start,P+"cond"),"delay");
            // Some producers store the start offset on the parallel group.
            var parent=n.Ancestors(P+"cTn").FirstOrDefault();
            if(parent!=null && Attr(parent,"nodeType")=="")
                delay+=Num(Child(Child(parent,P+"stCondLst"),P+"cond"),"delay");
            var change=new Change{id=id,fx=fx,visible=move||Attr(n,"presetClass")=="entr",route=route,
                accel=Num(n,"accel"),decel=Num(n,"decel"),
                first=first,last=last,delay=Math.Min(10000,Math.Max(0,delay)),
                ms=fx=="cut"?16:Math.Max(16,Math.Min(10000,time>1?time:450))};
            if(trigger!="withEffect" || effects.Count==1)
                effects.Add(Cue(fx,change.ms,trigger=="afterEffect"||trigger=="withEffect"));
            change.step=effects.Count-1;
            foreach(string key in change.Keys()) if(!initial.ContainsKey(key)) initial[key]=change.visible&&!move?1:0;
            changes.Add(change);
            if(changes.Count>1024 || initial.Count>8192 || changes.Sum(c=>c.last-c.first+1)>16384) throw new InvalidDataException("Animation limit exceeded");
        }
        static void WritePlane(BinaryWriter writer,Bitmap layer,Change c,int left=0,int top=0){
            using(var bytes=new MemoryStream()){
                layer.Save(bytes,ImageFormat.Png);
                writer.Write(c==null?"static":Cue(c.fx,c.ms,false));
                writer.Write(c==null?0:c.delay);
                writer.Write(c!=null && !c.visible);
                var route=c==null?null:c.route;
                bool timed=route==null && c!=null && (c.accel>0 || c.decel>0);
                writer.Write(route==null?(timed?Int32.MinValue:0):route.Length);
                if(timed){writer.Write(c.accel);writer.Write(c.decel);}
                if(route!=null){
                    writer.Write(left);writer.Write(top);
                    writer.Write(c.accel);writer.Write(c.decel);
                }
                if(route!=null) foreach(var point in route){writer.Write(point.X);writer.Write(point.Y);}
                writer.Write((int)bytes.Length);
                writer.Write(bytes.GetBuffer(),0,(int)bytes.Length);
            }
        }
        // Static runs are flattened only between consecutive animated objects.
        // This preserves occlusion even when a moving object crosses a foreground.
        void Layers(string file,int step,XElement tree,Dictionary<string,string> links,XElement layout,
                    Dictionary<string,int> show,Bitmap background){
            var active=changes.Where(c=>c.step==step).ToArray();
            if(active.Length==0 || active.Length>12 || (active.Length==1 && active[0].fx=="cut" && active[0].delay==0)) return;
            var shapes=tree.Elements().Where(IsDrawable).ToList();
            if(active.Any(c=>!shapes.Any(s=>Attr(s.Descendants(P+"cNvPr").FirstOrDefault(),"id")==c.id))) return;
            var path=Path.ChangeExtension(file,"fx");
            using(var writer=new BinaryWriter(File.Create(path+".tmp")))
            using(var layer=new Bitmap(width,height,PixelFormat.Format32bppArgb))
            using(var g=Graphics.FromImage(layer)){
                Quality(g);
                g.DrawImageUnscaled(background,0,0);
                bool dirty=true;
                foreach(var shape in shapes){
                    string id=Attr(shape.Descendants(P+"cNvPr").FirstOrDefault(),"id");
                    var group=active.Where(c=>c.id==id).ToArray();
                    if(group.Length==0){
                        Draw(g,shape,links,layout,show,step,0);
                        dirty=true;
                        continue;
                    }
                    var mask=new Dictionary<string,int>(show);
                    if(group.All(c=>c.first>=0)){
                        foreach(var item in group) foreach(string key in item.Keys()) mask[key]=1;
                        Draw(g,shape,links,layout,mask,step,0);
                        dirty=true;
                    }
                    if(dirty) WritePlane(writer,layer,null);
                    foreach(var item in group){
                        g.Clear(Color.Transparent);
                        mask[id]=0;
                        if(item.route!=null){
                            // Include everything that can enter the slide along the path.
                            int left=Math.Max(0,(int)Math.Ceiling(item.route.Max(p=>p.X)));
                            int top=Math.Max(0,(int)Math.Ceiling(item.route.Max(p=>p.Y)));
                            int w=width+left+Math.Max(0,(int)Math.Ceiling(-item.route.Min(p=>p.X)));
                            int h=height+top+Math.Max(0,(int)Math.Ceiling(-item.route.Min(p=>p.Y)));
                            if(w>4800 || h>4800 || w*h>6000000) throw new InvalidDataException("Motion bounds");
                            using(var expanded=new Bitmap(w,h,PixelFormat.Format32bppArgb))
                            using(var canvas=Graphics.FromImage(expanded)){
                                Quality(canvas);
                                canvas.TranslateTransform(left,top);
                                Draw(canvas,shape,links,layout,mask,step,0,item.first,item.last);
                                WritePlane(writer,expanded,item,left,top);
                            }
                            continue;
                        }
                        Draw(g,shape,links,layout,mask,step,0,item.first,item.last);
                        WritePlane(writer,layer,item);
                    }
                    g.Clear(Color.Transparent);
                    dirty=false;
                }
                if(dirty) WritePlane(writer,layer,null);
            }
            long size=new FileInfo(path+".tmp").Length;
            if(size>32*1024*1024){File.Delete(path+".tmp");return;}
            renderedBytes+=size;
            File.Move(path+".tmp",path);
        }
    }
}
