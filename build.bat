@echo off
REM One-click build. Requires Rust (https://rustup.rs) - the MSVC toolchain, which is the rustup default on Windows.
cargo build --release || goto :err
echo.
echo DONE:  target\release\ImageToPDF.exe
pause & exit /b
:err
echo BUILD FAILED & pause
