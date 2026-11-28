param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$IcoPath = ''
)
$ErrorActionPreference = 'Stop'
if ([string]::IsNullOrWhiteSpace($IcoPath)) {
    $IcoPath = Join-Path $PSScriptRoot '..\assets\ovo.ico'
}
$exe = (Resolve-Path $ExePath).Path
$ico = [System.IO.File]::ReadAllBytes((Resolve-Path $IcoPath).Path)
if ($ico.Length -lt 6) { throw 'invalid ico' }
$count = [BitConverter]::ToUInt16($ico, 4)

$sig = @'
using System;
using System.Runtime.InteropServices;
public class RI {
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
  public static extern IntPtr BeginUpdateResourceW(string file, bool deleteExisting);
  [DllImport("kernel32.dll", SetLastError=true)]
  public static extern bool UpdateResourceW(IntPtr h, IntPtr type, IntPtr name, ushort lang, byte[] data, uint size);
  [DllImport("kernel32.dll", SetLastError=true)]
  public static extern bool EndUpdateResourceW(IntPtr h, bool discard);
}
'@
if (-not ('RI' -as [type])) { Add-Type -TypeDefinition $sig }

$group = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($group)
$bw.Write([uint16]0)
$bw.Write([uint16]1)
$bw.Write([uint16]$count)
$images = @()
for ($i = 0; $i -lt $count; $i++) {
    $e = 6 + $i * 16
    $size = [BitConverter]::ToUInt32($ico, $e + 8)
    $offset = [BitConverter]::ToUInt32($ico, $e + 12)
    $data = New-Object byte[] $size
    [Array]::Copy($ico, $offset, $data, 0, $size)
    $images += , $data
    $bw.Write([byte]$ico[$e])
    $bw.Write([byte]$ico[$e + 1])
    $bw.Write([byte]$ico[$e + 2])
    $bw.Write([byte]0)
    $bw.Write([uint16][BitConverter]::ToUInt16($ico, $e + 4))
    $bw.Write([uint16][BitConverter]::ToUInt16($ico, $e + 6))
    $bw.Write([uint32]$size)
    $bw.Write([uint16]($i + 1))
}
$bw.Flush()
$groupBytes = $group.ToArray()
$bw.Dispose()

$h = [RI]::BeginUpdateResourceW($exe, $false)
if ($h -eq [IntPtr]::Zero) { throw ('BeginUpdateResource failed: ' + [Runtime.InteropServices.Marshal]::GetLastWin32Error()) }
try {
    for ($i = 0; $i -lt $images.Count; $i++) {
        $ok = [RI]::UpdateResourceW($h, [IntPtr]3, [IntPtr]($i + 1), 0, $images[$i], [uint32]$images[$i].Length)
        if (-not $ok) { throw ('UpdateResource ICON failed: ' + [Runtime.InteropServices.Marshal]::GetLastWin32Error()) }
    }
    $ok = [RI]::UpdateResourceW($h, [IntPtr]14, [IntPtr]1, 0, $groupBytes, [uint32]$groupBytes.Length)
    if (-not $ok) { throw ('UpdateResource GROUP_ICON failed: ' + [Runtime.InteropServices.Marshal]::GetLastWin32Error()) }
}
finally {
    [void][RI]::EndUpdateResourceW($h, $false)
}
Write-Output ('icon embedded: ' + $exe + ' (' + $count + ' sizes)')
