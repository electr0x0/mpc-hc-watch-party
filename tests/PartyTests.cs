using System;
using System.Collections.Generic;
using System.Linq;

/// A player that does what it is told, and reports it back the way MPC-HC does.
class FakePlayer : IPlayer
{
    public Party Party;
    public double Position, Rate = 1;
    public string Log = "";
    public bool HasFile { get; set; }
    public bool Paused { get; set; }
    public double Duration { get; set; }
    public double GetPosition() { return Position; }
    public void SetPaused(bool paused) { Paused = paused; Log += paused ? "pause " : "play "; Party.PlayStateChanged(); }
    public void Seek(double seconds) { Position = seconds; Log += "seek" + Math.Round(seconds) + " "; Party.Seeked(seconds); }
    public void SetSpeed(double rate) { Rate = rate; Log += "rate" + rate.ToString(System.Globalization.CultureInfo.InvariantCulture) + " "; }
    public void ShowMessage(string text) { }
}

static class PartyTests
{
    static FakePlayer player;
    static Party party;
    static double time;
    static List<Dictionary<string, object>> sent;

    static Dictionary<string, object> D(params object[] pairs)
    {
        var d = new Dictionary<string, object>();
        for (int i = 0; i < pairs.Length; i += 2) d[(string)pairs[i]] = pairs[i + 1];
        return d;
    }

    static void Check(bool ok, string what)
    {
        if (ok) return;
        Console.WriteLine("FAILED: " + what + "   [player did: " + player.Log + "at " + player.Position + "]");
        Environment.Exit(1);
    }

    /// Joins as "me" with a 1000 s file open and playing at 100 s; "sam" has a file open too if asked.
    static void Join(bool samWatching)
    {
        time = 50;
        sent = new List<Dictionary<string, object>>();
        player = new FakePlayer { HasFile = true, Duration = 1000, Position = 100 };
        party = new Party(player, "me", "room", m => sent.Add((Dictionary<string, object>)m), () => time);
        player.Party = party;
        party.FileOpened();
        party.Receive(D("Hello", D("username", "me")));
        List(samWatching);
    }

    static void List(bool samWatching)
    {
        party.Receive(D("List", D(
            "room", D("me", D("file", D("duration", player.Duration)), "sam", D("file", samWatching ? D("duration", 1000m) : D())),
            "other room", D("eve", D("file", D("duration", 5))))));
    }

    static void State(double position, bool paused, string by = "sam", bool seek = false, Dictionary<string, object> ignoring = null)
    {
        var state = D("playstate", D("position", position, "paused", paused, "doSeek", seek, "setBy", by), "ping", D("latencyCalculation", 7.5));
        if (ignoring != null) state["ignoringOnTheFly"] = ignoring;
        player.Log = "";
        party.Receive(D("State", state));
    }

    static Dictionary<string, object> LastState { get { return (Dictionary<string, object>)sent.Last(m => m.ContainsKey("State"))["State"]; } }
    static Dictionary<string, object> LastPlay
    {
        get { object play; return LastState.TryGetValue("playstate", out play) ? (Dictionary<string, object>)play : null; }
    }
    static void Acknowledge() { State(player.Position, player.Paused, "me", false, D("server", 1, "client", 1)); }

    static void Main()
    {
        Join(samWatching: false);
        Check(player.Paused && player.Position == 100, "the first file pauses where it is");
        Check(100.0.Equals(LastPlay["position"]) && true.Equals(LastPlay["doSeek"]), "the first file sets the party position");
        Check(string.Join(",", party.Members.Keys) == "me,sam", "only this party's members are listed");

        Join(samWatching: true);
        State(400, false);
        Check(player.Position == 400 && !player.Paused, "a newcomer follows the party");
        Check(7.5.Equals(((Dictionary<string, object>)LastState["ping"])["latencyCalculation"]), "pings are answered");

        time++; player.Position = 401;
        State(401, true);
        Check(player.Log == "pause ", "a friend's pause is followed");
        State(401, false);
        Check(player.Log == "play ", "a friend's play is followed");
        State(700, false, "sam", true);
        Check(player.Log == "seek700 ", "a friend's seek is followed");
        State(699.95, false);
        Check(player.Log == "", "small differences are left alone");

        State(699.7, false);
        Check(player.Rate == 0.95, "slightly ahead: slow down");
        State(699.8, false);
        Check(player.Log == "", "keeps slowing down until caught up");
        State(699.98, false);
        Check(player.Rate == 1, "caught up: normal speed");
        State(690, false);
        Check(player.Log == "seek690 ", "far ahead: jump");

        // My own actions reach the party, and are not undone by a state that was already on its way.
        int before = sent.Count;
        player.Paused = true; party.PlayStateChanged();
        Check(sent.Count == before + 1 && true.Equals(LastPlay["paused"]), "my pause is sent");
        State(690, false);
        Check(player.Log == "" && player.Paused, "an outdated state does not undo my pause");
        Acknowledge();
        Check(player.Log == "" && !LastState.ContainsKey("client"), "my change is confirmed quietly");

        // Several quick seeks: only the last position counts, sent once the first is confirmed.
        player.Position = 710; party.Seeked(710);
        before = sent.Count;
        player.Position = 720; party.Seeked(720);
        player.Position = 730; party.Seeked(730);
        Check(sent.Count == before, "seeks wait for the first to be confirmed");
        State(710, true, "me", true, D("server", 1, "client", 1));
        Check(player.Log == "" && 730.0.Equals(LastPlay["position"]) && true.Equals(LastPlay["doSeek"]), "the last seek wins");
        Acknowledge();

        // Round trip of 0.4 s: the party moved on 0.2 s while the message travelled.
        party.Receive(D("State", D("ping", D("clientLatencyCalculation", time - 0.4))));
        State(500, false, "sam", true);
        Check(Math.Abs(player.Position - 500.2) < 0.001, "travel time is added");

        // The end of the file is not a pause, and the next episode starts from its own beginning.
        player.Position = 999.8;
        State(999.8, false);
        party.ReachedEnd();
        before = sent.Count;
        player.Paused = true; party.PlayStateChanged();
        Check(sent.Count == before, "reaching the end does not pause the party");
        player.Position = 0;
        State(999.9, false);
        Check(player.Log == "" && (double)LastPlay["position"] > 999, "a finished player neither restarts nor drags others back");
        party.FileClosed();
        State(500, false);
        Check(player.Log == "" && Math.Abs((double)LastPlay["position"] - 500.2) < 0.001, "no file: the party's own position is repeated");
        State(999.9, false);
        player.Position = 3; player.Duration = 1100; player.Paused = false;
        party.FileOpened();
        List(samWatching: true);
        Check(player.Paused && 3.0.Equals(LastPlay["position"]), "the next episode starts the party over, paused");

        party.Disconnected();
        party.Receive(D("Hello", D("username", "me")));
        List(samWatching: true);
        State(50, false);
        Check(player.Position == 50 && !player.Paused, "after reconnecting the party is followed again");

        // Hostile or broken input.
        party.Receive(D("State", D("playstate", D("position", "x", "paused", "yes")), "Set", D("user", D("bob", null)), "Hello", null));
        try { party.Receive(D("Error", D("message", "no"))); Check(false, "server errors surface"); }
        catch (PartyException) { }

        // Chat send & receive (both dictionary and plain string payloads).
        Join(samWatching: true);
        string chatWho = "", chatMsg = "";
        party.ChatReceived += (w, m) => { chatWho = w; chatMsg = m; };
        party.SendChat("  hello movie night  ");
        Check("hello movie night".Equals(sent.Last()["Chat"]), "chat message is sent trimmed");
        party.Receive(D("Chat", D("username", "sam", "message", "popcorn ready")));
        Check(chatWho == "sam" && chatMsg == "popcorn ready", "dict chat message is received");
        party.Receive(D("Chat", "system note"));
        Check(chatWho == "Party" && chatMsg == "system note", "string chat message is received");

        // Readiness toggle & incoming user readiness updates.
        var activities = new List<string>();
        party.Activity += (k, t) => activities.Add(k + ":" + t);
        party.SetReady(true);
        var setBody = (Dictionary<string, object>)sent.Last(m => m.ContainsKey("Set"))["Set"];
        var readyBody = (Dictionary<string, object>)setBody["ready"];
        Check(true.Equals(readyBody["isReady"]) && party.IsReady && party.MemberReady["me"] == true, "ready state is sent and stored");
        party.Receive(D("Set", D("ready", D("username", "sam", "isReady", true, "manuallyInitiated", true))));
        Check(party.MemberReady["sam"] == true && activities.Any(a => a.Contains("sam is ready")), "friend ready state updates and logs activity");
        int logged = activities.Count;
        party.Receive(D("Set", D("ready", D("username", "me", "isReady", true))));
        party.Receive(D("Set", D("ready", D("username", "sam", "isReady", true))));
        party.Receive(D("Set", D("ready", D("username", "bob", "isReady", null)), "Chat", null));
        Check(activities.Count == logged && party.MemberReady["bob"] == null, "own echoes, repeats and unknown states are not announced");

        // RTT history recorded for sparkline.
        party.Receive(D("State", D("ping", D("clientLatencyCalculation", time - 0.12))));
        Check(party.RttHistory.Count >= 1 && party.RttHistory.Last() > 100, "RTT history captures latency sample");

        Console.WriteLine("All party tests passed.");
    }
}
