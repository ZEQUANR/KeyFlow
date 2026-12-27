param([switch] $Test)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$fx = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$compiler = Join-Path $fx 'csc.exe'
$references = @("/r:$fx\WPF\PresentationFramework.dll","/r:$fx\WPF\PresentationCore.dll","/r:$fx\WPF\WindowsBase.dll","/r:$fx\System.Xaml.dll")
New-Item -ItemType Directory -Force -Path dist,build | Out-Null
& .\src\Icon.ps1
$flags = @('/nologo','/optimize+','/codepage:65001','/platform:anycpu','/resource:src\Shell.xaml,Shell.xaml','/win32manifest:src\app.manifest')
$files = (Get-ChildItem src -Filter *.cs).FullName
& $compiler @references @flags /t:winexe /win32icon:build\KeyFlow.ico /out:dist\KeyFlow.exe @files
if ($LASTEXITCODE) {throw 'Build failed'}
Get-Item dist\KeyFlow.exe | Select-Object Name,Length
if ($Test) {
    & $compiler @references @flags /t:exe /main:KeyFlow.Checks /out:build\Checks.exe @files tests\Checks.cs
    if ($LASTEXITCODE) {throw 'Test build failed'}
    & .\build\Checks.exe
    if ($LASTEXITCODE) {throw 'Tests failed'}
}
