@echo off
rem CAT Rust dev launcher: puts the portable MinGW toolchain on PATH for cargo.
rem Usage: tauri-dev.cmd  (from D:\cat-rust\app)
set PATH=D:\cat-rust\tools\mingw\mingw64\bin;%PATH%
cd /d D:\cat-rust\app
npm run dev
