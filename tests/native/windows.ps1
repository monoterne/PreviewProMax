param(
  [Parameter(Mandatory)] [string] $Portable,
  [Parameter(Mandatory)] [string] $Installer,
  [Parameter(Mandatory)] [uint16] $Machine
)

$ErrorActionPreference = 'Stop'
$env:PPM_PROFILE_DIR = Join-Path $env:RUNNER_TEMP 'native-profile'
$env:GPUI_DISABLE_DIRECT_COMPOSITION = '1'

Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class ViewerFrame {
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string className, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern bool SystemParametersInfoW(uint action, uint param, out Rect rect, uint flags);
    [DllImport("user32.dll")] static extern bool MoveWindow(IntPtr window, int x, int y, int width, int height, bool repaint);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr LoadLibraryEx(string path, IntPtr file, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindResource(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32.dll")] static extern bool FreeLibrary(IntPtr module);

    public static bool HasIcon(string path, int id) {
        IntPtr module = LoadLibraryEx(path, IntPtr.Zero, 2);
        if (module == IntPtr.Zero) return false;
        try { return FindResource(module, new IntPtr(id), new IntPtr(14)) != IntPtr.Zero; }
        finally { FreeLibrary(module); }
    }

    public static IntPtr Find(uint processId) {
        IntPtr window = IntPtr.Zero;
        while ((window = FindWindowEx(IntPtr.Zero, window, null, null)) != IntPtr.Zero) {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner == processId && IsWindowVisible(window)) return window;
        }
        return IntPtr.Zero;
    }

    public static int[] Read(IntPtr window) {
        IntPtr previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect;
            if (!GetWindowRect(window, out rect)) throw new Exception("GetWindowRect failed");
            return new[] { rect.Left, rect.Top, rect.Right, rect.Bottom };
        } finally { SetThreadDpiAwarenessContext(previous); }
    }

    public static void Move(IntPtr window) {
        IntPtr previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            // keep the full test window above the taskbar to avoid clamping on restore
            const uint SPI_GETWORKAREA = 0x0030;
            Rect work;
            if (!SystemParametersInfoW(SPI_GETWORKAREA, 0, out work, 0)) throw new Exception("Cannot read desktop work area");
            const int inset = 32;
            int width = Math.Min(900, work.Right - work.Left - 2 * inset);
            int height = Math.Min(640, work.Bottom - work.Top - 2 * inset);
            Console.WriteLine($"Desktop work area: {work.Left} {work.Top} {work.Right} {work.Bottom}");
            if (!MoveWindow(window, work.Left + inset, work.Top + inset, width, height, true)) throw new Exception("MoveWindow failed");
        } finally { SetThreadDpiAwarenessContext(previous); }
    }
}
'@

function Assert-AppMachine([string] $Path) {
  if (![ViewerFrame]::HasIcon($Path, 1)) { throw "Missing application icon in $Path" }
  if (![ViewerFrame]::HasIcon($Path, 2)) { throw "Missing PDF icon in $Path" }
  if ((Get-Item -LiteralPath $Path).VersionInfo.ProductName -ne 'Preview Pro Max') {
    throw "Missing product information in $Path"
  }
  $signature = Get-AuthenticodeSignature -FilePath $Path
  if ($signature.Status -notin @('Valid','NotSigned')) { throw "Invalid Authenticode signature on $Path" }
  Write-Host "$Path  $($signature.Status)"
  $imports = & llvm-objdump.exe -p $Path | Select-String 'DLL Name'
  if ($LASTEXITCODE -ne 0 -or !$imports) { throw 'Cannot inspect imported libraries' }
  Write-Host ($imports -join [Environment]::NewLine)
  if ($imports -match 'vcruntime|msvcp[0-9]|WebView2|mupdf') { throw 'Non-portable DLL dependency' }
  $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
  try {
    # the dos header points to the pe signature, followed by the coff machine id
    $reader.BaseStream.Position = 0x3C
    $reader.BaseStream.Position = $reader.ReadInt32()
    if ($reader.ReadUInt32() -ne 0x4550) { throw "Missing PE signature in $Path" }
    $actual = $reader.ReadUInt16()
    if ($actual -ne $Machine) {
      throw ('{0} has machine 0x{1:X4}, expected 0x{2:X4}' -f $Path, $actual, $Machine)
    }
  } finally {
    $reader.Dispose()
  }
}

function Test-PdfOpen([string] $Path, [string] $Fixture, [string] $Forward) {
  $forwarded = $false
  $session = Join-Path $env:PPM_PROFILE_DIR 'sessions.json'
  $app = Start-Process -FilePath $Path -ArgumentList ('"{0}"' -f $Fixture) -PassThru
  try {
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    do {
      $app.Refresh()
      if ($app.HasExited) { throw "Viewer $Path exited with code $($app.ExitCode)" }
      if ([ViewerFrame]::Find($app.Id) -ne [IntPtr]::Zero -and (Test-Path -LiteralPath $session)) {
        $saved = Get-Content -LiteralPath $session -Raw | ConvertFrom-Json
        $paths = $saved.windows | ForEach-Object { $_.tabs } | ForEach-Object { $_.path }
        if ($paths -contains $Fixture) {
          if (!$Forward -or ($forwarded -and $paths -contains $Forward -and $saved.windows.Count -eq 1)) { return }
          if (!$forwarded) {
            $name = Split-Path $Forward -Leaf
            $other = Start-Process -FilePath $Path -WorkingDirectory (Split-Path $Forward) -ArgumentList ('"{0}"' -f $name) -PassThru
            if (!$other.WaitForExit(30000)) {
              Stop-Process -InputObject $other -Force
              throw 'The second instance did not exit'
            }
            if ($other.ExitCode -ne 0) { throw 'The second instance could not forward a file' }
            $forwarded = $true
          }
        }
      }
      Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Timed out opening $Fixture in $Path"
  } finally {
    if (!$app.HasExited) {
      Stop-Process -InputObject $app -Force
      $app.WaitForExit()
    }
    $app.Dispose()
  }
}

function Wait-ViewerWindow([Diagnostics.Process] $App) {
  for ($attempt = 0; $attempt -lt 120; $attempt++) {
    $App.Refresh()
    if ($App.HasExited) { throw "Viewer exited with code $($App.ExitCode)" }
    $window = [ViewerFrame]::Find($App.Id)
    if ($window -ne [IntPtr]::Zero) { return $window }
    Start-Sleep -Milliseconds 250
  }
  throw 'Timed out waiting for the viewer window'
}

function Test-FrameRestore([string] $Path, [string] $Fixture) {
  $session = Join-Path $env:PPM_PROFILE_DIR 'sessions.json'
  $app = Start-Process -FilePath $Path -PassThru
  try {
    $window = Wait-ViewerWindow $app
    $before = Get-Content -LiteralPath $session -Raw | ConvertFrom-Json
    $previous = ($before.windows | Where-Object { $_.tabs.path -contains $Fixture } | Select-Object -First 1).frame
    [ViewerFrame]::Move($window)
    $expected = [ViewerFrame]::Read($window)
    $stored = $false
    for ($attempt = 0; $attempt -lt 80; $attempt++) {
      $saved = Get-Content -LiteralPath $session -Raw | ConvertFrom-Json
      $frame = ($saved.windows | Where-Object { $_.tabs.path -contains $Fixture } | Select-Object -First 1).frame
      # compare physical bounds after relaunch despite gpui saving logical coordinates
      if ($frame.kind -eq 'desktop' -and $frame.position -and ($frame.position -join ',') -ne ($previous.position -join ',')) {
        $stored = $true
        break
      }
      Start-Sleep -Milliseconds 250
    }
    if (!$stored) { throw "Viewer did not save the moved window at $expected. Session: $(ConvertTo-Json $saved -Compress -Depth 8)" }
    Stop-Process -InputObject $app -Force
    $app.WaitForExit()
    $app.Dispose()
    $app = Start-Process -FilePath $Path -PassThru
    $restored = [ViewerFrame]::Read((Wait-ViewerWindow $app))
    if (($restored -join ',') -ne ($expected -join ',')) {
      throw "Expected restored window at $expected, got $restored"
    }
  } finally {
    if (!$app.HasExited) {
      Stop-Process -InputObject $app -Force
      $app.WaitForExit()
    }
    $app.Dispose()
  }
}

$portablePath = (Resolve-Path -LiteralPath $Portable).Path
$installerPath = (Resolve-Path -LiteralPath $Installer).Path
$fixture = Join-Path $env:RUNNER_TEMP 'preview-test.pdf'
$installedFixture = Join-Path $env:RUNNER_TEMP 'preview installed test.pdf'
Copy-Item -LiteralPath $fixture -Destination $installedFixture

Assert-AppMachine $portablePath
$marker = Join-Path $env:RUNNER_TEMP 'ui-passed'
foreach ($flags in @('--smoke-test', ('--ui-test "{0}"' -f $marker))) {
  # capture gui test output so release panic locations reach ci logs without a console
  $stdout = Join-Path $env:RUNNER_TEMP 'viewer-out.log'
  $stderr = Join-Path $env:RUNNER_TEMP 'viewer-err.log'
  $test = Start-Process -FilePath $portablePath -ArgumentList $flags -Wait -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
  Get-Content -LiteralPath $stdout, $stderr
  if ($test.ExitCode -ne 0) {
    if (Test-Path -LiteralPath $marker) { Get-Content -LiteralPath $marker }
    throw "Portable test $flags exited with code $($test.ExitCode)"
  }
}
if (!(Test-Path -LiteralPath $marker) -or (Get-Content -LiteralPath $marker -Raw).Trim() -ne 'ok') { throw 'Native UI did not pass' }

# check the installed app's architecture because the nsis stub is always 32-bit
$installDir = Join-Path $env:RUNNER_TEMP 'Preview Pro Max'
$setup = Start-Process -FilePath $installerPath -ArgumentList "/S /D=$installDir" -PassThru -Wait
if ($setup.ExitCode -ne 0) { throw "NSIS installer exited with code $($setup.ExitCode)" }
$installedApp = Join-Path $installDir 'preview-pro-max.exe'
Assert-AppMachine $installedApp
if ((Get-FileHash $installedApp).Hash -ne (Get-FileHash $portablePath).Hash) { throw 'Installer changed the app executable' }
$association = Get-Item 'HKCU:\Software\Classes\com.previewpromax.viewer\shell\open\command'
if ($association.GetValue('') -ne ('"{0}" "%1"' -f $installedApp)) { throw 'Missing PDF open command' }
$icon = Get-Item 'HKCU:\Software\Classes\com.previewpromax.viewer\DefaultIcon'
if ($icon.GetValue('') -ne ('"{0}",-2' -f $installedApp)) { throw 'Incorrect PDF icon' }
$forward = Join-Path $env:RUNNER_TEMP 'forwarded document.pdf'
Copy-Item -LiteralPath $fixture -Destination $forward
Test-PdfOpen $installedApp $installedFixture $forward
Test-FrameRestore $installedApp $installedFixture
Test-PdfOpen $portablePath $fixture
$remove = Start-Process -FilePath (Join-Path $installDir 'uninstall.exe') -ArgumentList '/S' -Wait -PassThru
for ($i = 0; $i -lt 100 -and (Test-Path $installedApp); $i++) { Start-Sleep -Milliseconds 100 }
if ($remove.ExitCode -ne 0 -or (Test-Path $installedApp)) { throw 'Uninstall failed' }
