using System;
using System.Linq;
using System.Drawing;
using System.Xml.Linq;
using System.Collections.Generic;


partial class Presentation {
    static XElement defaults, theme, masterStyles;
    static string First(IEnumerable<XElement> chain,string attr,string fallback) {
        return chain.Select(e=>Attr(e,attr)).FirstOrDefault(s=>s!="") ?? fallback;
    }
    static XElement FirstChild(IEnumerable<XElement> chain,string tag) {
        return chain.Select(e=>Child(e,A+tag)).FirstOrDefault(e=>e!=null);
    }
    static int Number(IEnumerable<XElement> chain,string attr,int fallback) {
        return DrawingNumber(First(chain,attr,""),fallback);
    }
    static string Face(IEnumerable<XElement> chain,bool east) {
        // Empty script font entries delegate to the next style.
        string face=First(chain.Select(e=>Child(e,A+(east?"ea":"latin"))),"typeface","");
        if(face.StartsWith("+") && theme!=null) {
            var group=theme.Descendants(A+(face.StartsWith("+mj")?"majorFont":"minorFont")).FirstOrDefault();
            face=Attr(Child(group,A+(face.EndsWith("-ea")?"ea":"latin")),"typeface");
            if(face=="" && group!=null && (east || First(chain.Select(e=>Child(e,A+"latin")),"typeface","").EndsWith("-ea"))){
                var lang=First(chain,"lang","").ToLowerInvariant();
                string script=lang.StartsWith("ja")?"Jpan":lang.StartsWith("ko")?"Hang":
                    (lang=="zh-tw" || lang=="zh-hk" || lang=="zh-mo" || lang.StartsWith("zh-hant"))?"Hant":"Hans";
                face=Attr(group.Elements(A+"font").FirstOrDefault(f=>Attr(f,"script")==script),"typeface");
            }
        }
        return face=="" || face.StartsWith("+") ? (east?"Microsoft YaHei":"Calibri") : face;
    }
    class Fragment {
        public string text;
        public Font font;
        public float advance,ascent,shift;
        public XElement fill;
        public XElement outline;
    }
    class Row {
        public List<Fragment> parts=new List<Fragment>();
        public float width,height,ascent,top,left,alignment,leading;
        public int paragraph;
    }
    static float Spacing(XElement sp,float line,float fallback) {
        if(sp==null) return fallback;
        if(sp.Element(A+"spcPts")!=null) return Num(sp.Element(A+"spcPts"),"val")*127f*scale;
        return Num(sp.Element(A+"spcPct"),"val")*0.00001f*line;
    }
    static IEnumerable<string> Tokens(string text,bool tracking){
        // Keep combining marks and surrogate pairs in the same glyph cluster.
        var elements=System.Globalization.StringInfo.GetTextElementEnumerator(text);
        var word=new System.Text.StringBuilder();
        while(elements.MoveNext()){
            string token=elements.GetTextElement();
            if(!tracking && ((token[0]>='!' && token[0]<='~') || (token[0]<0x2e80 && Char.IsLetterOrDigit(token[0])))){
                word.Append(token);
                continue;
            }
            if(word.Length>0){yield return word.ToString();word.Clear();}
            yield return token;
        }
        if(word.Length>0)yield return word.ToString();
    }
    static void Text(Graphics g,XElement body,RectangleF box,bool title,XElement layoutBody=null,XElement cell=null,Func<int,bool> visible=null) {
        var props=body.Element(A+"bodyPr");
        var inheritedProps=Child(layoutBody,A+"bodyPr");
        if(inheritedProps!=null) {
            props=props==null?new XElement(A+"bodyPr"):new XElement(props);
            foreach(var a in inheritedProps.Attributes()) if(props.Attribute(a.Name)==null) props.SetAttributeValue(a.Name,a.Value);
            Func<XElement,bool> autofit=e=>e.Name==A+"spAutoFit" || e.Name==A+"normAutofit" || e.Name==A+"noAutofit";
            if(!props.Elements().Any(autofit)){
                var inherited=inheritedProps.Elements().FirstOrDefault(autofit);
                if(inherited!=null)props.Add(new XElement(inherited));
            }
        }
        var outer=box;
        if(Attr(props,"vert")=="vert" || Attr(props,"vert")=="vert270"){
            box=new RectangleF(box.X+(box.Width-box.Height)/2,box.Y+(box.Height-box.Width)/2,box.Height,box.Width);
        }
        float left=Num(cell,"marL",Num(props,"lIns",91440))*scale;
        box.X+=left;
        box.Width-=left+Num(cell,"marR",Num(props,"rIns",91440))*scale;
        float top=Num(cell,"marT",Num(props,"tIns",45720))*scale;
        box.Y+=top;
        box.Height-=top+Num(cell,"marB",Num(props,"bIns",45720))*scale;
        if(box.Width<=0 || box.Height<=0) return;
        var normal=Child(props,A+"normAutofit");
        float lineReduction=Math.Min(0.2f,Math.Max(0,Num(normal,"lnSpcReduction")/100000f));
        int columns=Math.Max(1,Math.Min(16,Num(props,"numCol",1)));
        float gap=Num(props,"spcCol")*scale;
        if(columns>1 && gap>=0 && gap*(columns-1)<box.Width)
            box.Width=(box.Width-gap*(columns-1))/columns;
        else columns=1;
        float pitch=box.Width+gap;
        // Some substitute fonts are wider than the face used by the author.
        // In a short auto-sized shape tolerate small overruns, then fit the
        // complete line. Explicit line breaks and genuinely long lines still wrap.
        bool autoBox=cell==null && columns==1 && Child(props,A+"spAutoFit")!=null;
        bool nearFit=false;
        var rows=new List<Row>();
        var fonts=new Dictionary<Tuple<string,float,FontStyle,bool>,Font>();
        float total=0;
        using(var fmt=StringFormat.GenericTypographic){
            fmt.FormatFlags|=StringFormatFlags.MeasureTrailingSpaces|StringFormatFlags.NoWrap;
            try{
                int paragraph=-1;
                var counters=new Dictionary<string,int>();
                foreach(var p in body.Elements(A+"p")) {
                    paragraph++;
                    var pp=p.Element(A+"pPr");
                    string level="lvl"+(Num(pp,"lvl")+1)+"pPr";
                    var list=body.Element(A+"lstStyle");
                    var inherited=Child(layoutBody,A+"lstStyle");
                    var master=Child(masterStyles,P+(title?"titleStyle":layoutBody!=null?"bodyStyle":"otherStyle"));
                    var styles=new[]{pp,Child(list,A+level),Child(list,A+"defPPr"),Child(inherited,A+level),Child(inherited,A+"defPPr"),layoutBody!=null?Child(master,A+level):null,Child(defaults,A+level),Child(defaults,A+"defPPr"),Child(master,A+level)};
                    var align=First(styles,"algn",title?"ctr":"l");
                    float indent=Number(styles,"marL",0)*scale;
                    float space=box.Width-indent-Number(styles,"marR",0)*scale;
                    var bulletStyle=styles.FirstOrDefault(s=>s!=null && s.Elements().Any(e=>e.Name==A+"buNone"||e.Name==A+"buChar"||e.Name==A+"buAutoNum"));
                    var numbering=Child(bulletStyle,A+"buAutoNum");
                    string bullet=Attr(Child(bulletStyle,A+"buChar"),"char");
                    if(numbering!=null){
                        int number;
                        if(!counters.TryGetValue(level,out number)) number=Num(numbering,"startAt",1);
                        counters[level]=number+1;
                        string type=Attr(numbering,"type");
                        bullet=number+(type.Contains("Paren")?")":".");
                    }else counters.Remove(level);
                    float firstOffset=Number(styles,"indent",0)*scale;
                    var row=new Row();
                    bool first=true;
                    Action<bool> finish=(wrapped)=>{
                        if(row.height==0) return;
                        if(first) total+=Spacing(FirstChild(styles,"spcBef"),row.height,0);
                        float offset=first?firstOffset:0;
                        first=false;
                        row.paragraph=paragraph;
                        float free=space-offset-row.width;
                        row.alignment=align=="ctr"?0.5f:align=="r"?1:0;
                        row.left=indent+offset+free*row.alignment;
                        if((align=="dist" || (wrapped && align=="just")) && free>0){
                            var slots=row.parts.Take(row.parts.Count-1).Where(f=>align=="dist" || String.IsNullOrWhiteSpace(f.text) || f.text[0]>=0x2e80).ToArray();
                            foreach(var f in slots) f.advance+=free/slots.Length;
                        }
                        float line=Spacing(FirstChild(styles,"lnSpc"),row.height,row.height)*(1-lineReduction);
                        row.top=total+(line-row.height)*0.85f;
                        total+=line;
                        rows.Add(row);
                        row=new Row();
                    };
                    var runs=p.Elements().Where(e=>e.Name==A+"r"||e.Name==A+"fld"||e.Name==A+"br").ToList();
                    if(runs.Count==0) runs.Add(p);
                    foreach(var r in runs) {
                        if(r.Name==A+"br"){finish(false);continue;}
                        var chain=new[]{r==p?p.Element(A+"endParaRPr"):r.Element(A+"rPr")}.Concat(styles.Select(s=>Child(s,A+"defRPr"))).ToArray();
                        var size=Math.Max(1,Math.Min(600,Number(chain,"sz",title?3600:1800)*127f*scale*Num(Child(props,A+"normAutofit"),"fontScale",100000)/100000f));
                        var bold=First(chain,"b","0");
                        var italic=First(chain,"i","0");
                        var fs=(bold=="1"||bold=="true"?FontStyle.Bold:FontStyle.Regular) |
                            (italic=="1"||italic=="true"?FontStyle.Italic:FontStyle.Regular) |
                            (First(chain,"u","none")!="none"?FontStyle.Underline:FontStyle.Regular);
                        var fill=chain.FirstOrDefault(e=>Child(e,A+"solidFill")!=null || Child(e,A+"gradFill")!=null);
                        string text=(string)r.Element(A+"t")??" ";
                        if(r==runs[0] && bullet!=""){
                            // The marker has its own font and alignment. In a hanging
                            // list the first run begins at marL, like the wrapped lines.
                            var markerFace=Attr(FirstChild(styles,"buFont"),"typeface");
                            if(markerFace=="" || markerFace.StartsWith("+"))markerFace=Face(chain,false);
                            var markerStyle=FontStyle.Regular;
                            float markerSize=Math.Max(1,Math.Min(600,
                                Num(FirstChild(styles,"buSzPts"),"val",0)>0
                                ? Num(FirstChild(styles,"buSzPts"),"val")*127f*scale
                                : size*Num(FirstChild(styles,"buSzPct"),"val",100000)/100000f));
                            var markerKey=Tuple.Create(markerFace,markerSize,markerStyle,false);
                            Font marker;
                            if(!fonts.TryGetValue(markerKey,out marker)){
                                marker=new Font(markerFace,markerSize,markerStyle,GraphicsUnit.Pixel);
                                fonts[markerKey]=marker;
                            }
                            var symbol=bullet;
                            if(markerFace.Equals("Wingdings",StringComparison.OrdinalIgnoreCase)){
                                if(marker.Name=="Wingdings" && symbol.Length==1 && symbol[0]<256)
                                    symbol=((char)(0xf000+symbol[0])).ToString();
                                else if(marker.Name!="Wingdings")
                                    symbol=bullet=="ü"?"✓":bullet=="p"?"□":bullet;
                            }
                            float spaceForMarker=firstOffset<0?-firstOffset:g.MeasureString(symbol+" ",marker,PointF.Empty,fmt).Width;
                            var markerColor=FirstChild(styles,"buClr");
                            row.parts.Add(new Fragment{text=symbol,font=marker,advance=spaceForMarker,
                                ascent=markerSize*marker.FontFamily.GetCellAscent(markerStyle)/marker.FontFamily.GetEmHeight(markerStyle),
                                fill=markerColor==null?fill:new XElement(A+"rPr",new XElement(A+"solidFill",markerColor.Elements()))});
                            row.width+=spaceForMarker;
                        }
                        float shift=Number(chain,"baseline",0)*size/100000f;
                        float tracking=Number(chain,"spc",0)*127f*scale;
                        if(shift!=0)size*=0.65f;
                        foreach(var token in Tokens(text,tracking!=0)){
                            var face=Face(chain,token[0]>=0x2e80);
                            bool east=token[0]>=0x2e80;
                            var key=Tuple.Create(face,size,fs,east);
                            Font font;
                            if(!fonts.TryGetValue(key,out font)){
                                font=new Font(face,size,fs,GraphicsUnit.Pixel);
                                if(font.Name=="Microsoft Sans Serif" && face!=font.Name && face.StartsWith("汉仪",StringComparison.Ordinal)){
                                    font.Dispose();
                                    font=new Font("SimSun",size,fs,GraphicsUnit.Pixel);
                                } else if(font.Name=="Microsoft Sans Serif" && face!=font.Name &&
                                   (east || face.StartsWith("Helvetica",StringComparison.OrdinalIgnoreCase) ||
                                    face.StartsWith("PingFang",StringComparison.OrdinalIgnoreCase))){
                                    font.Dispose();
                                    font=new Font(east?"Microsoft YaHei":"Arial",size,fs,GraphicsUnit.Pixel);
                                }
                                fonts[key]=font;
                            }
                            float advance=g.MeasureString(token,font,PointF.Empty,fmt).Width+tracking;
                            if(token=="\t"){
                                float tab=Math.Max(1,Number(styles,"defTabSz",914400)*scale);
                                advance=tab-row.width%tab;
                            }
                            if(row.width>0 && row.width+advance+(first?firstOffset:0)>space+(cell==null?0.5f:size*0.2f) &&
                               Attr(props,"wrap")!="none" && !String.IsNullOrWhiteSpace(token) &&
                               !"，。、！？：；）】》”.!?".Contains(token)){
                                if(autoBox && first && box.Height<=size*1.9f && row.width+advance+firstOffset<=space*1.12f)
                                    nearFit=true;
                                else finish(true);
                            }
                            var family=font.FontFamily;
                            float ascent=size*family.GetCellAscent(fs)/family.GetEmHeight(fs);
                            row.parts.Add(new Fragment{text=token,font=font,advance=advance,ascent=ascent,fill=fill,
                                outline=FirstChild(chain,"ln"),shift=shift});
                            row.width+=advance;
                            // Classic Windows CJK faces share a low GDI ascent. Align mixed
                            // Latin/CJK runs to the paragraph baseline, 80% of a 1.2 em line.
                            bool classic=font.Name=="SimSun" || font.Name=="宋体" ||
                                font.Name=="KaiTi" || font.Name=="楷体" || font.Name=="SimHei" ||
                                font.Name=="黑体" || font.Name=="FangSong" || font.Name=="仿宋";
                            row.ascent=Math.Max(row.ascent,classic?Math.Max(ascent,size*0.96f):ascent);
                            row.height=Math.Max(row.height,size*1.2f);
                            if(font.Name=="Microsoft YaHei" || font.Name=="微软雅黑"){
                                row.leading=Math.Max(row.leading,size*(family.GetLineSpacing(fs)/(float)family.GetEmHeight(fs)-1.2f));
                            }
                        }
                    }
                    finish(false);
                    if(rows.Count>0) total+=Spacing(FirstChild(styles,"spcAft"),rows.Last().height,0);
                }
                var anchor=Attr(cell,"anchor",Attr(props,"anchor",title?"ctr":"t"));
                var state=g.Save();
                if(cell!=null || Attr(props,"vertOverflow")=="clip" || Attr(props,"horzOverflow")=="clip")
                    g.SetClip(outer,System.Drawing.Drawing2D.CombineMode.Intersect);
                string vertical=Attr(props,"vert");
                if(Num(props,"rot")!=0 || vertical=="vert" || vertical=="vert270"){
                    float cx=outer.X+outer.Width/2,cy=outer.Y+outer.Height/2;
                    g.TranslateTransform(cx,cy);
                    g.RotateTransform(Num(props,"rot")/60000f+(vertical=="vert"?90:vertical=="vert270"?-90:0));
                    g.TranslateTransform(-cx,-cy);
                }
                if((normal!=null || (nearFit && rows.Count==1)) && columns==1 && total>0 && rows.Count>0){
                    float fit=Math.Min(1,Math.Min(normal!=null?box.Height/total:1,box.Width/Math.Max(1,rows.Max(r=>r.width))));
                    if(fit<1){
                        g.TranslateTransform(box.X,box.Y);
                        g.ScaleTransform(fit,fit);
                        g.TranslateTransform(-box.X,-box.Y);
                        float extra=box.Width/fit-box.Width;
                        foreach(var row in rows) row.left+=extra*row.alignment;
                        box.Height/=fit;
                    }
                }
                if(columns==1) box.Y+=(box.Height-total)*(anchor=="ctr"?0.5f:anchor=="b"?1:0);
                int column=0;
                float origin=0;
                foreach(var row in rows) {
                    if(column+1<columns && row.top>origin && row.top-origin+row.height>box.Height){
                        origin=row.top;
                        column++;
                    }
                    if(visible!=null && !visible(row.paragraph)) continue;
                    float x=box.X+row.left+column*pitch;
                    // GDI+ includes internal leading in YaHei's cell ascent.
                    // Anchor the baseline at the em box for presentation text.
                    float leading=cell==null && row.leading>0
                        ? Math.Max(0,row.ascent-row.height/1.2f)+row.leading*(anchor=="b"?1:anchor=="ctr"?0.5f:0) : 0;
                    var lineBox=new RectangleF(x,box.Y+row.top-origin-leading,row.parts.Sum(p=>p.advance),row.height);
                    foreach(var part in row.parts) {
                        var point=new PointF(x,box.Y+row.top-origin-leading+row.ascent-part.ascent-part.shift);
                        using(var b=FillBrush(part.fill,lineBox,Color.Black)){
                            float stroke=Num(part.outline,"w")*scale;
                            var color=Paint(Child(part.outline,A+"solidFill"),Color.Transparent);
                            if(stroke>0 && stroke<=part.font.Size && color.A>0){
                                using(var glyph=new System.Drawing.Drawing2D.GraphicsPath())
                                using(var pen=new Pen(color,stroke)){
                                    glyph.AddString(part.text,part.font.FontFamily,(int)part.font.Style,part.font.Size,point,fmt);
                                    pen.LineJoin=System.Drawing.Drawing2D.LineJoin.Round;
                                    g.FillPath(b,glyph);
                                    g.DrawPath(pen,glyph);
                                }
                            }else g.DrawString(part.text,part.font,b,point,fmt);
                        }
                        x+=part.advance;
                    }
                }
                g.Restore(state);
            } finally {foreach(var f in fonts.Values) f.Dispose();}
        }
    }
    static void Table(Graphics g,XElement table,RectangleF box){
        var grid=table.Element(A+"tblGrid");
        if(grid==null)return;
        var cols=grid.Elements(A+"gridCol").Select(c=>Num(c,"w")*scale).ToArray();
        var rows=table.Elements(A+"tr").ToArray();
        var heights=rows.Select(r=>Num(r,"h")*scale).ToArray();
        float y=box.Y;
        for(int i=0;i<rows.Length;i++){
            float x=box.X;int j=0;
            foreach(var c in rows[i].Elements(A+"tc")){
                if(j>=cols.Length) break;
                if(Num(c,"hMerge")==0 && Num(c,"vMerge")==0){
                    var bounds=new RectangleF(x,y,cols.Skip(j).Take(Num(c,"gridSpan",1)).Sum(),heights.Skip(i).Take(Num(c,"rowSpan",1)).Sum());
                    var style=c.Element(A+"tcPr");
                    using(var brush=new SolidBrush(Paint(Child(style,A+"solidFill"),Color.Transparent))) g.FillRectangle(brush,bounds);
                    foreach(string side in new[]{"L","R","T","B"}){
                        var ln=Child(style,A+("ln"+side));
                        if(ln==null || ln.Element(A+"noFill")!=null)continue;
                        using(var pen=new Pen(Paint(ln.Element(A+"solidFill"),Color.Black),Math.Max(1,Num(ln,"w")*scale)))
                            g.DrawLine(pen,side=="R"?bounds.Right:x,side=="B"?bounds.Bottom:y,side=="L"?x:bounds.Right,side=="T"?y:bounds.Bottom);
                    }
                    var body=c.Element(A+"txBody");
                    if(body!=null && body.Descendants(A+"t").Any()) Text(g,body,bounds,false,null,style);
                }
                x+=cols[j++];
            }
            y+=heights[i];
        }
    }
}
