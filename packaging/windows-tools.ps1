# Dot-source this from the build shell. MuPDF compiles with MSVC and uses
# Visual Studio's libclang to generate the Rust bindings.
$ppmRustHost = (rustc -vV | Select-String '^host: ').Line -replace '^host: '
$ppmArchitecture = switch ($ppmRustHost) {
    'x86_64-pc-windows-msvc' { 'x64' }
    'aarch64-pc-windows-msvc' { 'ARM64' }
    default { throw "Use the native x64 or ARM64 Windows MSVC Rust toolchain. Found: $ppmRustHost" }
}
$ppmVswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $ppmVswhere -PathType Leaf)) {
    throw 'Install Visual Studio Build Tools with Desktop development with C++.'
}
$ppmVs = & $ppmVswhere -latest -products '*' -requires Microsoft.Component.MSBuild Microsoft.VisualStudio.Component.VC.Llvm.Clang -property installationPath
if (-not $ppmVs) {
    throw 'Select C++ Clang Compiler for Windows in Visual Studio Installer.'
}
$ppmLlvm = Join-Path $ppmVs "VC\Tools\Llvm\$ppmArchitecture\bin"
foreach ($ppmTool in 'libclang.dll', 'clang.exe', 'llvm-objdump.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $ppmLlvm $ppmTool) -PathType Leaf)) {
        throw "Missing $ppmTool in $ppmLlvm. Install Visual Studio's C++ Clang Compiler for Windows."
    }
}
$env:LIBCLANG_PATH = $ppmLlvm
$env:CLANG_PATH = Join-Path $ppmLlvm 'clang.exe'
$env:PATH = "$ppmLlvm;$env:PATH"
