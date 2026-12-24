@echo off
rem Uses the C# compiler and WPF that ship with Windows, so there is nothing to install.
setlocal
cd /d "%~dp0"
set NET=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319
set CSC=%NET%\csc.exe /nologo /warnaserror /optimize
set APP=/lib:%NET%\WPF /r:PresentationFramework.dll /r:PresentationCore.dll /r:WindowsBase.dll /r:System.Xaml.dll /r:UIAutomationTypes.dll /r:System.Security.dll
if not exist bin mkdir bin
%CSC% /target:winexe /out:bin\mpc-hc-watch-party.exe /win32icon:src\app.ico %APP% /resource:src\Styles.xaml,Styles.xaml /resource:src\MainWindow.xaml,MainWindow.xaml /resource:src\MiniWindow.xaml,MiniWindow.xaml src\*.cs || exit /b 1
%CSC% /out:bin\tests.exe /r:System.Security.dll tests\*.cs src\Party.cs src\PartyText.cs src\Settings.cs || exit /b 1
bin\tests.exe
