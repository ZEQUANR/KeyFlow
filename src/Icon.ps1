# Render the same keyboard mark used in the window header at common shell sizes.
Add-Type -AssemblyName PresentationCore,WindowsBase
$icons = @(16,24,32,48,64,128,256)
$writer = [System.IO.BinaryWriter]::new([System.IO.File]::Create((Join-Path $PWD 'build\KeyFlow.ico')))
try {
    $writer.Write([uint16]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]$icons.Count)
    $offset = 6+16*$icons.Count
    $buffers = [System.Collections.ArrayList]::new()
    foreach ($size in $icons) {
        $drawing = [Windows.Media.DrawingVisual]::new()
        $dc = $drawing.RenderOpen()
        $rect = [Windows.Rect]::new(0,0,$size,$size)
        $radius = [double]$size*0.235
        $brush = [Windows.Media.SolidColorBrush]::new([Windows.Media.Color]::FromRgb(49,92,231))
        $dc.DrawRoundedRectangle($brush,$null,$rect,$radius,$radius)
        $type = [Windows.Media.Typeface]::new('Segoe MDL2 Assets')
        $glyph = [Windows.Media.FormattedText]::new([string][char]0xE765,[Globalization.CultureInfo]::InvariantCulture,[Windows.FlowDirection]::LeftToRight,$type,($size*0.74),[Windows.Media.Brushes]::White,1.0)
        $point = [Windows.Point]::new((($size-$glyph.Width)/2),(($size-$glyph.Height)/2))
        $dc.DrawText($glyph,$point)
        $dc.Close()
        $bitmap = [Windows.Media.Imaging.RenderTargetBitmap]::new($size,$size,96,96,[Windows.Media.PixelFormats]::Pbgra32)
        $bitmap.Render($drawing)
        $encoder = [Windows.Media.Imaging.PngBitmapEncoder]::new()
        $encoder.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($bitmap))
        $ms = [IO.MemoryStream]::new()
        $encoder.Save($ms)
        [void]$buffers.Add($ms.ToArray())
        $writer.Write([byte]($size%256))
        $writer.Write([byte]($size%256))
        $writer.Write([uint16]0)
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([int]$ms.Length)
        $writer.Write([int]$offset)
        $offset += $ms.Length
        $ms.Dispose()
    }
    foreach ($buffer in $buffers) { $writer.Write([byte[]]$buffer) }
} finally { $writer.Dispose() }
