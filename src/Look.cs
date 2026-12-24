using System;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Markup;
using System.Windows.Media;
using Microsoft.Win32;

/// Colours, and the XAML files built into the exe.
static class Look
{
    //                               light      dark
    static readonly string[][] colours = {
        new[] { "Window",           "#F3F3F4", "#18191B" },
        new[] { "Surface",          "#FFFFFF", "#222326" },
        new[] { "Raised",           "#E9E9EB", "#303236" },
        new[] { "Field",            "#FFFFFF", "#1C1D20" },
        new[] { "FieldLine",        "#8E9097", "#6D7078" },
        new[] { "Line",             "#DEDFE2", "#36383D" },
        new[] { "Track",            "#C3C5CA", "#4A4D54" },
        new[] { "Text",             "#1B1C1F", "#F1F1F2" },
        new[] { "TextSoft",         "#5B5E66", "#A7AAB2" },
        new[] { "Sync",             "#14805E", "#58C79B" },
        new[] { "Warn",             "#94520A", "#E3AC5B" } };

    static bool dark;

    [DllImport("dwmapi.dll")]
    static extern int DwmSetWindowAttribute(IntPtr window, int attribute, ref int value, int size);

    public static object Load(string name)
    {
        using (Stream file = Assembly.GetExecutingAssembly().GetManifestResourceStream(name)) return XamlReader.Load(file);
    }

    /// theme: "light", "dark" or "system".
    public static void Apply(string theme)
    {
        dark = theme == "dark" || (theme != "light" && WindowsIsDark());
        foreach (var colour in colours)
        {
            var brush = new SolidColorBrush((Color)ColorConverter.ConvertFromString(colour[dark ? 2 : 1]));
            brush.Freeze();
            Application.Current.Resources[colour[0]] = brush;
        }
        foreach (Window window in Application.Current.Windows) TitleBar(window);
    }

    static bool WindowsIsDark()
    {
        return 0.Equals(Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme", 1));
    }

    public static void TitleBar(Window window)
    {
        IntPtr handle = new WindowInteropHelper(window).Handle;
        if (handle == IntPtr.Zero) return;
        int on = dark ? 1 : 0;
        DwmSetWindowAttribute(handle, 20, ref on, 4);                       // dark title bar
        var back = ((SolidColorBrush)Application.Current.Resources["Window"]).Color;
        int colour = back.R | back.G << 8 | back.B << 16;
        DwmSetWindowAttribute(handle, 35, ref colour, 4);                   // Windows 11: same colour as the window
    }
}
