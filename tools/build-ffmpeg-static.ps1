# Builds FFmpeg as static MSVC libraries with only the decoders SlideDiff needs.
# Usage (from anywhere):  pwsh tools\build-ffmpeg-static.ps1
# Needs: Visual Studio (MSVC), MSYS2 with make/diffutils/pkgconf, nasm and the FFmpeg source
# unpacked in .tools\src (see learnings in the rust-builder skill), the dav1d source there too, and
# meson + ninja in .tools\buildpy (uv venv buildpy; uv pip install --python buildpy meson ninja).
# Output: third_party\ffmpeg-static\{include,lib}
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$src = "$root\.tools\src\ffmpeg-8.1"
$out = "$root\third_party\ffmpeg-static"
$nasm = "$root\.tools\src\nasm-2.16.03"
$vcvars = 'C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat'

$decoders = 'libdav1d,av1,h264,hevc,mpeg4,mpeg2video,mpeg1video,vp8,vp9,vc1,wmv1,wmv2,wmv3,msmpeg4v1,msmpeg4v2,msmpeg4v3,prores,mjpeg,gif,png,bmp,tiff,webp,rawvideo'
$demuxers = 'mov,matroska,mpegts,mpegps,avi,asf,flv,gif,ivf,h264,hevc,m4v,mpegvideo,image2'
$parsers = 'h264,hevc,mpeg4video,mpegvideo,vp8,vp9,vc1,mjpeg,av1,gif'

# --disable-everything also turns hardware decoding off; name what the app uses.
$hwaccels = (('h264','hevc','vp9','av1','vc1','wmv3','mpeg2' | ForEach-Object { "${_}_d3d11va", "${_}_d3d11va2", "${_}_dxva2" }) -join ',')

$flags = @(
  '--toolchain=msvc', '--arch=x86_64', '--target-os=win64',
  '--disable-everything', '--disable-autodetect', '--disable-programs', '--disable-doc', '--disable-network',
  '--disable-avdevice', '--disable-avfilter', '--disable-swresample', '--disable-debug',
  '--disable-shared', '--enable-static',
  '--enable-d3d11va', '--enable-dxva2', "--enable-hwaccel=$hwaccels",
  "--enable-decoder=$decoders", "--enable-demuxer=$demuxers", "--enable-parser=$parsers",
  '--enable-protocol=file', '--enable-swscale',
  '--enable-libdav1d', '--pkg-config-flags=--static',
  "--prefix=$($out -replace '\\','/')"
)

$msys = 'C:\msys64'
$bash = @"
export MSYS2_PATH_TYPE=inherit
export PATH="`$(cygpath -u '$nasm'):`$PATH"
export PKG_CONFIG_PATH="`$(cygpath -u '$out')/lib/pkgconfig"
cd "`$(cygpath -u '$src')"
# MSVC's link.exe must win over MSYS2's /usr/bin/link.exe.
which cl.exe >/dev/null || { echo "cl.exe is not on PATH (vcvars64 did not load)"; exit 1; }
export PATH="`$(dirname "`$(which cl.exe)"):`$PATH"
./configure $($flags -join ' ') > '$($root -replace '\\','/')/.tools/src/configure.log' 2>&1 || { tail -30 '$($root -replace '\\','/')/.tools/src/configure.log'; exit 1; }
make -j`$(nproc) > '$($root -replace '\\','/')/.tools/src/make.log' 2>&1 || { tail -40 '$($root -replace '\\','/')/.tools/src/make.log'; exit 1; }
make install >> '$($root -replace '\\','/')/.tools/src/make.log' 2>&1
echo BUILD_OK
"@
$script = "$root\.tools\src\build.sh"
[IO.File]::WriteAllText($script, $bash.Replace("`r`n", "`n"))
# vcvars64.bat finds Visual Studio with vswhere, which is not on PATH by itself.
$env:PATH = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"
# Set here, not with `set` in cmd, which would keep a trailing space in the value.
$env:MSYS2_PATH_TYPE = 'inherit'
# dav1d first (AV1 video and AVIF pictures): static, same C runtime as FFmpeg and the app.
$dav1d = "$root\.tools\src\dav1d-1.5.1"
# Recent MSVC rejects __has_include_next even behind `defined(__clang__) &&` (C7780); that branch
# is only for clang-cl, so drop the test.
$atomic = "$dav1d\include\compat\msvc\stdatomic.h"
(Get-Content $atomic -Raw).Replace('#if defined(__clang__) && __has_include_next(<stdatomic.h>)', '#if defined(__clang__)') | Set-Content $atomic -NoNewline
$py = "$root\.tools\buildpy\Scripts"
$env:PATH = "$py;$nasm;$env:PATH"
$meson = "`"$py\meson.exe`""
$setup = if (Test-Path "$dav1d\build\build.ninja") { '--reconfigure' } else { '' }
cmd /c "`"$vcvars`" >nul && $meson setup $setup `"$dav1d\build`" `"$dav1d`" --default-library=static --buildtype=release -Db_vscrt=mt -Denable_tools=false -Denable_tests=false --libdir=lib --prefix=`"$out`" && $meson install -C `"$dav1d\build`""
if ($LASTEXITCODE -ne 0) { throw 'dav1d build failed' }
# MSVC linkers look for dav1d.lib; meson names it libdav1d.a.
Copy-Item "$out\lib\libdav1d.a" "$out\lib\dav1d.lib" -Force

cmd /c "`"$vcvars`" >nul && $msys\usr\bin\bash.exe -l `"$script`""
if ($LASTEXITCODE -ne 0) { throw "FFmpeg build failed, see $root\.tools\src (configure.log, make.log)" }
# Cargo bundles static libraries into the FFmpeg crate and does not notice new .lib files.
Push-Location "$root"
cargo clean --release -p ffmpeg-sys-the-third -p ffmpeg-the-third
Pop-Location
