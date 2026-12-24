using System;
using System.Reflection;
using System.Runtime.Versioning;
using System.Windows;

[assembly: AssemblyTitle("MPC-HC Watch Party")]
[assembly: AssemblyProduct("MPC-HC Watch Party")]
[assembly: AssemblyVersion("3.0.0")]
[assembly: TargetFramework(".NETFramework,Version=v4.8")]   // without it .NET falls back to outdated TLS versions

static class Program
{
    [STAThread]
    static void Main()
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnMainWindowClose };
        app.Resources.MergedDictionaries.Add((ResourceDictionary)Look.Load("Styles.xaml"));
        app.Run(new MainWindow(new Settings(Settings.DefaultPath)));
    }
}
