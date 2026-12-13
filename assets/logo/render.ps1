# Renders the PadRelay logo (concept C "Line pad"): PNGs, padrelay.ico, preview.png.
# Re-runnable: powershell -ExecutionPolicy Bypass -File assets\logo\render.ps1
Add-Type -AssemblyName System.Drawing
$out = $PSScriptRoot
function RR($x,$y,$w,$h,$r){ $p=New-Object Drawing.Drawing2D.GraphicsPath; $k=2*$r
 $p.AddArc($x,$y,$k,$k,180,90); $p.AddArc($x+$w-$k,$y,$k,$k,270,90); $p.AddArc($x+$w-$k,$y+$h-$k,$k,$k,0,90); $p.AddArc($x,$y+$h-$k,$k,$k,90,90); $p.CloseFigure(); $p }
function Col($h){ [Drawing.ColorTranslator]::FromHtml($h) }
function Pen($h,$w){ $p=New-Object Drawing.Pen (Col $h),$w; $p.StartCap='Round';$p.EndCap='Round';$p.LineJoin='Round'; $p }
function Badge($g){ $b=New-Object Drawing.Drawing2D.LinearGradientBrush ([Drawing.PointF]::new(0,0)),([Drawing.PointF]::new(256,256)),(Col '#FF7A3D'),(Col '#DB2777')
 $g.FillPath($b,(RR 0 0 256 256 56)) }
$white = New-Object Drawing.SolidBrush ([Drawing.Color]::White)
# Full artwork (sizes >= 32). Keep in sync with padrelay.svg.
function DrawFull($g){
 Badge $g
 $g.TranslateTransform(3,-2); $pw=Pen '#FFFFFF' 18
 $p=New-Object Drawing.Drawing2D.GraphicsPath
 $p.AddLine(132,164,82,164); $p.AddArc(46,92,72,72,90,90); $p.AddLine(46,128,46,120)
 $p.AddArc(46,84,72,72,180,90); $p.AddLine(82,84,162,84); $p.AddArc(126,84,72,72,270,90)
 $p.AddLine(198,120,198,176)
 $g.DrawPath($pw,$p)
 $g.DrawLines($pw,@([Drawing.PointF]::new(182,160),[Drawing.PointF]::new(198,176),[Drawing.PointF]::new(214,160)))
 $pd=Pen '#FFFFFF' 9; $pd.StartCap='Flat'; $pd.EndCap='Flat'
 $g.DrawLine($pd,76,124,104,124); $g.DrawLine($pd,90,110,90,138)
 $g.FillEllipse($white,138,114,20,20) }
# Small artwork (16/20/24 px): bolder stroke, larger pad, bigger d-pad and dot, short arrow.
function DrawSmall($g){
 Badge $g
 $g.TranslateTransform(8,0); $pw=Pen '#FFFFFF' 26
 $x0=28;$y0=66;$x1=196;$y1=170;$rad=40
 $p=New-Object Drawing.Drawing2D.GraphicsPath
 $p.AddLine(128,$y1,$x0+$rad,$y1); $p.AddArc($x0,$y1-2*$rad,2*$rad,2*$rad,90,90); $p.AddLine($x0,$y1-$rad,$x0,$y0+$rad)
 $p.AddArc($x0,$y0,2*$rad,2*$rad,180,90); $p.AddLine($x0+$rad,$y0,$x1-$rad,$y0); $p.AddArc($x1-2*$rad,$y0,2*$rad,2*$rad,270,90)
 $p.AddLine($x1,$y0+$rad,$x1,$y1+12)
 $g.DrawPath($pw,$p)
 $g.DrawLines($pw,@([Drawing.PointF]::new($x1-17,$y1-4),[Drawing.PointF]::new($x1,$y1+13),[Drawing.PointF]::new($x1+17,$y1-4)))
 $pd=Pen '#FFFFFF' 15; $pd.StartCap='Flat'; $pd.EndCap='Flat'
 $g.DrawLine($pd,66,118,110,118); $g.DrawLine($pd,88,96,88,140)
 $g.FillEllipse($white,134,102,32,32) }
function Setup($g){ $g.SmoothingMode='AntiAlias'; $g.PixelOffsetMode='HighQuality'; $g.InterpolationMode='HighQualityBicubic' }
function Render($g,$small,$x,$y,$s){ $st=$g.Save(); $g.TranslateTransform($x,$y); $g.ScaleTransform($s/256,$s/256); if($small){DrawSmall $g}else{DrawFull $g}; $g.Restore($st) }
function Bmp($s,$small){ $bm=New-Object Drawing.Bitmap $s,$s,([Drawing.Imaging.PixelFormat]::Format32bppArgb); $g=[Drawing.Graphics]::FromImage($bm); Setup $g; $g.Clear([Drawing.Color]::Transparent); Render $g $small 0 0 $s; $g.Dispose(); $bm }
function PngBytes($bm){ $ms=New-Object IO.MemoryStream; $bm.Save($ms,[Drawing.Imaging.ImageFormat]::Png); ,$ms.ToArray() }

# PNGs (small variant for <= 24 px)
$smallMax = 24
foreach($s in 16,24,32,48,64,128,256){ $bm=Bmp $s ($s -le $smallMax); $bm.Save("$out\padrelay-$s.png"); $bm.Dispose() }

# ICO with PNG-compressed entries
$sizes = 16,20,24,32,40,48,64,256
$blobs = foreach($s in $sizes){ $bm=Bmp $s ($s -le $smallMax); $b=PngBytes $bm; $bm.Dispose(); ,$b }
$ms=New-Object IO.MemoryStream; $bw=New-Object IO.BinaryWriter $ms
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$off = 6 + 16*$sizes.Count
for($i=0;$i -lt $sizes.Count;$i++){ $s=$sizes[$i]; $d= if($s -ge 256){0}else{$s}
 $bw.Write([byte]$d); $bw.Write([byte]$d); $bw.Write([byte]0); $bw.Write([byte]0); $bw.Write([uint16]1); $bw.Write([uint16]32)
 $bw.Write([uint32]$blobs[$i].Length); $bw.Write([uint32]$off); $off += $blobs[$i].Length }
foreach($b in $blobs){ $bw.Write([byte[]]$b) }
$bw.Flush(); [IO.File]::WriteAllBytes("$out\padrelay.ico",$ms.ToArray())

# Preview: 256 + 32 + 16 on light and dark
$bm=New-Object Drawing.Bitmap 760,380; $g=[Drawing.Graphics]::FromImage($bm); Setup $g; $g.TextRenderingHint='AntiAliasGridFit'
$g.Clear((Col '#F3F4F6'))
$g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::White)),10,10,360,360)
$g.FillRectangle((New-Object Drawing.SolidBrush (Col '#0B0F1A')),390,10,360,360)
$fs=New-Object Drawing.Font 'Segoe UI',9
foreach($k in 0,1){ $bx=10+$k*380
 Render $g $false ($bx+52) 30 256
 $g.DrawImage((Bmp 32 $false),$bx+60,305)
 $g.DrawImage((Bmp 16 $true),$bx+120,313)
 $g.DrawImage((Bmp 24 $true),$bx+170,309)
 $b2= if($k){New-Object Drawing.SolidBrush (Col '#9CA3AF')}else{New-Object Drawing.SolidBrush (Col '#6B7280')}
 $g.DrawString('32   16   24',$fs,$b2,$bx+60,345) }
$bm.Save("$out\preview.png"); $g.Dispose(); $bm.Dispose()
