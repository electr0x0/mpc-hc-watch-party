using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;
using System.Text;

/// What the app remembers on this PC. Never sent anywhere.
class Settings
{
    readonly string path;
    public string Name = "", Server = "syncplay.pl:8999", Password = "", Theme = "system", MpcPath = "";
    public bool Topmost, Tray, ConfirmLeave = true, PlayerMessages = true, ChatOverVideo = true, PauseOnLeave, AutoStart;
    public readonly List<string> Rooms = new List<string>(), Files = new List<string>();

    public static string DefaultPath
    {
        get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "mpc-hc-watch-party", "settings.txt"); }
    }

    public Settings(string path)
    {
        this.path = path;
        string[] lines;
        try { lines = File.ReadAllLines(path); }
        catch (IOException) { return; }
        catch (UnauthorizedAccessException) { return; }
        foreach (string line in lines)
        {
            int split = line.IndexOf('=');
            if (split <= 0) continue;
            string value = line.Substring(split + 1).Trim();
            if (value == "") continue;
            bool on = value == "1";
            switch (line.Substring(0, split).Trim())
            {
                case "name": Name = value.Length > 16 ? value.Substring(0, 16) : value; break;
                case "server": Server = value; break;
                case "password": Password = Unprotect(value); break;
                case "theme":   // version 2 had four named themes
                    Theme = value == "light" || value == "studio-light" ? "light" : value == "system" ? "system" : "dark";
                    break;
                case "mpcPath": MpcPath = value; break;
                case "topmost": Topmost = on; break;
                case "tray": Tray = on; break;
                case "confirmLeave": ConfirmLeave = on; break;
                case "osd": PlayerMessages = on; break;
                case "chatOverVideo": ChatOverVideo = on; break;
                case "pauseOnLeave": PauseOnLeave = on; break;
                case "autoStart": AutoStart = on; break;
                case "room": Rooms.Add(value); break;
                case "recentFile": Files.Add(value); break;
            }
        }
    }

    /// Puts an item first in a recent list, and drops the oldest.
    public static void Remember(List<string> list, string item, int keep)
    {
        list.RemoveAll(old => string.Equals(old, item, StringComparison.OrdinalIgnoreCase));
        list.Insert(0, item);
        if (list.Count > keep) list.RemoveRange(keep, list.Count - keep);
    }

    public void Save()
    {
        var lines = new List<string> {
            "name=" + Name, "server=" + Server, "password=" + Protect(Password), "theme=" + Theme, "mpcPath=" + MpcPath,
            "topmost=" + Flag(Topmost), "tray=" + Flag(Tray), "confirmLeave=" + Flag(ConfirmLeave), "osd=" + Flag(PlayerMessages),
            "chatOverVideo=" + Flag(ChatOverVideo), "pauseOnLeave=" + Flag(PauseOnLeave), "autoStart=" + Flag(AutoStart) };
        foreach (string room in Rooms) lines.Add("room=" + room);
        foreach (string file in Files) lines.Add("recentFile=" + file);
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            File.WriteAllLines(path + ".tmp", lines);
            if (File.Exists(path)) File.Replace(path + ".tmp", path, null);
            else File.Move(path + ".tmp", path);
        }
        catch (IOException) { }                    // losing a preference must not interrupt a film
        catch (UnauthorizedAccessException) { }
    }

    static string Flag(bool on) { return on ? "1" : "0"; }

    // Encrypted by Windows for this user account.
    static string Protect(string text)
    {
        return text == "" ? "" : Convert.ToBase64String(ProtectedData.Protect(Encoding.UTF8.GetBytes(text), null, DataProtectionScope.CurrentUser));
    }

    static string Unprotect(string text)
    {
        try { return Encoding.UTF8.GetString(ProtectedData.Unprotect(Convert.FromBase64String(text), null, DataProtectionScope.CurrentUser)); }
        catch (FormatException) { return ""; }
        catch (CryptographicException) { return ""; }   // copied from another PC or account
    }
}
