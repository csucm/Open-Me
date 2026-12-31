# Offline artwork source. Render with pwsh -STA, without opening a window.
using namespace System.Windows
using namespace System.Windows.Media
using namespace System.Windows.Media.Imaging
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore, WindowsBase
$out = Join-Path $PSScriptRoot 'assets/Approved'

# Coordinates in a 34-unit tile. Match the original 136 px compact icons.
$high = 'M 16.6,4.9 C 17.1,10.4 12.1,11.3 12.7,16.4 C 10.5,15.8 9.7,14.1 9.7,12.7 C 4,19.5 7.7,28.1 16.9,28.1 C 25.1,28.1 29.8,20.4 24.3,13.2 C 24.2,15.2 23.4,16.5 21.7,17.3 C 22.6,11.7 20.3,7.7 16.6,4.9 Z'
$core = 'M 13.4,27.4 C 11.6,23.4 15.2,22.1 16.9,18.9 C 17.7,21.7 22.1,23.1 20.2,27.5'
$silent = 'M 13.1,27.3 C 6.5,25.8 5.1,19.4 8.5,14.8 C 8.6,17.2 10.2,18.5 11.7,17.7 C 15.6,15.5 8.1,11.8 15.2,5.5 C 15.9,10.8 20.6,11.9 21.6,15.4'
$flake = 'M 22,17.4 V 29 M 16.98,20.3 L 27.02,26.1 M 16.98,26.1 L 27.02,20.3'
$fork = 'M 20.45,18.6 L 22,20.15 L 23.55,18.6'

foreach ($mode in 'high','silent') {
    foreach ($theme in 'dark','light','mask') {
        $paper, $ink = switch ("$mode-$theme") {
            high-dark    { '#45343D'; '#FF8A81' }
            high-light   { '#F8E2E2'; '#C42E35' }
            silent-dark  { '#2C3E54'; '#83C9FF' }
            silent-light { '#DFECFC'; '#1264B5' }
            default      { 'Transparent'; 'White' }
        }
        $visual = [DrawingVisual]::new()
        $dc = $visual.RenderOpen()
        $dc.PushTransform([ScaleTransform]::new(4,4))
        $dc.DrawRoundedRectangle([Brush]$paper, $null, [Rect]::new(0,0,34,34), 10.5, 10.5)
        $pen = [Pen]::new([Brush]$ink, 1.95)
        $pen.StartLineCap = $pen.EndLineCap = [PenLineCap]::Round
        $pen.LineJoin = [PenLineJoin]::Round
        if ($mode -eq 'high') {
            $dc.DrawGeometry($null, $pen.Clone(), [Geometry]::Parse($high))
            $pen.Thickness = 1.8
            $dc.DrawGeometry($null, $pen, [Geometry]::Parse($core))
        } else {
            $dc.DrawGeometry($null, $pen.Clone(), [Geometry]::Parse($silent))
            $pen.Thickness = 1.55
            $dc.DrawGeometry($null, $pen.Clone(), [Geometry]::Parse($flake))
            $pen.Thickness = 1.32
            foreach ($i in 0..5) {
                $dc.PushTransform([RotateTransform]::new(60*$i,22,23.2))
                $dc.DrawGeometry($null, $pen, [Geometry]::Parse($fork))
                $dc.Pop()
            }
        }
        $dc.Pop()
        $dc.Close()
        $bmp = [RenderTargetBitmap]::new(136,136,96,96,[PixelFormats]::Pbgra32)
        $bmp.Render($visual)
        $encoder = [PngBitmapEncoder]::new()
        $encoder.Frames.Add([BitmapFrame]::Create($bmp))
        $file = [IO.File]::Create((Join-Path $out "mode-performance-$mode-$theme-compact.png"))
        try { $encoder.Save($file) } finally { $file.Dispose() }
    }
}
