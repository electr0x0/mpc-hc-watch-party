using System;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;

/// The texts people type, paste and share.
public static class PartyText
{
    /// A time such as 1:23 or 1:02:33, standing on its own in a message.
    public static readonly Regex Time = new Regex(@"(?<![\d:.])(?:\d{1,2}:[0-5]?\d|\d{1,3}):[0-5]\d(?![\d:])");

    public static string NewCode()
    {
        const string letters = "abcdefghjkmnpqrstuvwxyz23456789";   // no look-alikes
        var random = new byte[12];
        using (var generator = RandomNumberGenerator.Create()) generator.GetBytes(random);
        var text = new StringBuilder();
        foreach (byte b in random) text.Append(letters[b % letters.Length]);
        return text.ToString();
    }

    public static string Invite(string code, string server)
    {
        return "Join my watch party in MPC-HC.\r\nParty code: " + code + "\r\nServer: " + server +
            "\r\nGet the app: https://github.com/electr0x0/mpc-hc-watch-party/releases/latest";
    }

    /// Finds the code (and server) in a pasted invite. False if the text is not an invite.
    public static bool ReadInvite(string text, out string code, out string server)
    {
        var codeMatch = Regex.Match(text ?? "", @"Party code:[ \t]*(\S+)", RegexOptions.IgnoreCase);
        var serverMatch = Regex.Match(text ?? "", @"Server:[ \t]*([\w.\-]+(:\d{1,5})?)", RegexOptions.IgnoreCase);
        code = codeMatch.Groups[1].Value;
        server = serverMatch.Groups[1].Value;
        return codeMatch.Success;
    }

    /// Reads seconds, m:ss or h:mm:ss.
    public static bool ReadTime(string text, out double seconds)
    {
        seconds = 0;
        text = (text ?? "").Trim();
        if (!Regex.IsMatch(text, @"^\d{1,6}$") && !Regex.IsMatch(text, "^" + Time + "$")) return false;
        foreach (string part in text.Split(':')) seconds = seconds * 60 + int.Parse(part, CultureInfo.InvariantCulture);
        return true;
    }

    public static bool ReadServer(string text, out string host, out int port)
    {
        host = (text ?? "").Trim();
        port = 8999;
        int colon = host.LastIndexOf(':');
        if (colon >= 0)
        {
            if (!int.TryParse(host.Substring(colon + 1), NumberStyles.None, CultureInfo.InvariantCulture, out port)) return false;
            host = host.Substring(0, colon);
        }
        return host != "" && port > 0 && port < 65536;
    }
}
