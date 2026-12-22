conpty.dll and OpenConsole.exe, x64, from the NuGet package Microsoft.Windows.Console.ConPTY
1.24.261001001 (https://github.com/microsoft/terminal), unmodified and signed by Microsoft.

Why: the ConPTY built into Windows 10 swallows the alternate-screen and mouse-mode sequences
of full-screen programs and drops the wheel reports sent back to them. portable-pty loads a
conpty.dll next to the executable in preference to the system one; OpenConsole.exe must sit
beside it. crates/core/build.rs puts both there, packaging/windows/kiln.iss installs them.

5afea6c9480e2c7dfd195376dd10996b0ae25cdc6f014e6247fd8aedc8c34852 *conpty.dll
6f8e68dec4e8e5e15a54ecc8afa127b0e62139edc004ffbb4892125ff01d5737 *OpenConsole.exe
