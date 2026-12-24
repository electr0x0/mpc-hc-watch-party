using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Security.Cryptography;
using System.Text;

public interface IPlayer
{
    bool HasFile { get; }
    bool Paused { get; }
    double Duration { get; }
    double GetPosition();
    void SetPaused(bool paused);
    void Seek(double seconds);
    void SetSpeed(double rate);
    void ShowMessage(string text);
}

public class PartyException : Exception
{
    public PartyException(string message) : base(message) { }
}

/// Keeps one player in step with a party. Speaks the Syncplay protocol (JSON messages); has no I/O of its own.
public class Party
{
    const double SeekDrift = 2;        // further off than this: jump
    const double SlowDrift = 0.15;     // further ahead than this: play slower until caught up
    const double CaughtUp = 0.04;
    const double SlowRate = 0.95;
    const double UserSeek = 1;         // the player moved further than this from the party: a person did it
    const double NextEpisode = 0.8;    // party is past this share of the old file: a newly opened file starts over

    readonly IPlayer player;
    readonly string room;
    readonly Action<object> send;
    readonly Func<double> clock;

    /// Everyone in the party, with the length of the file they have open (null: none).
    public readonly SortedDictionary<string, double?> Members = new SortedDictionary<string, double?>();
    /// Readiness state per member (null: unknown / server disabled).
    public readonly Dictionary<string, bool?> MemberReady = new Dictionary<string, bool?>();
    /// Recent smoothed RTT latency samples (milliseconds) for sparkline diagnostics.
    public readonly List<double> RttHistory = new List<double>();
    public string Name { get; private set; }
    public string Room { get { return room; } }
    public bool Connected { get { return connected; } }
    public bool Synced { get { return synced; } }
    public bool PartyPaused { get { return partyPaused; } }
    public bool Slowed { get { return slowed; } }
    public bool IsReady { get { return isReady; } }
    public double Position { get { return PartyNow; } }
    /// Password of the server, if it has one.
    public string Password = "";
    public bool PauseWhenSomeoneLeaves;
    /// Everyone (at least two people) has a video open and is marked ready.
    public bool EveryoneReady
    {
        get { bool? ready; return Members.Count > 1 && Members.All(m => m.Value != null && MemberReady.TryGetValue(m.Key, out ready) && ready == true); }
    }
    /// How many seconds later things happen in this copy than in everyone else's (another release, a longer intro).
    public double Offset
    {
        get { return offset; }
        set
        {
            offset = value;
            if (synced && !ended) SeekPlayer(PartyNow);
        }
    }
    public double RttMs { get { return averageRtt * 1000.0; } }
    public double LastDriftMs { get; private set; }
    public event Action Changed = delegate { };
    public event Action StateUpdated = delegate { };
    public event Action<string, string> ChatReceived = delegate { };
    public event Action<string> Activity = delegate { };

    bool connected, waitingForList, adoptNext, synced, slowed, ended, isReady;
    bool fileJustOpened, switchedFile, unsentChange, unsentSeek;
    double lastDuration, offset;
    double partyPosition, partyUpdated;
    bool partyPaused = true;
    int clientIgnoring, serverIgnoring;
    double rtt, averageRtt;

    public Party(IPlayer player, string name, string room, Action<object> send, Func<double> clock)
    {
        this.player = player;
        this.room = room;
        this.send = send;
        this.clock = clock;
        Name = name;
    }

    /// Where this player is, in the party's time.
    double OwnPosition() { return Math.Max(0, player.GetPosition() - offset); }
    void SeekPlayer(double partyTime) { player.Seek(Math.Max(0, partyTime + offset)); }

    double PartyNow { get { return partyPosition + (partyPaused ? 0 : clock() - partyUpdated); } }

    public void SendHello()
    {
        var hello = new Dictionary<string, object> {
            { "username", Name },
            { "room", Msg("name", room) },
            { "version", "1.2.255" },     // what Syncplay clients send for old servers
            { "realversion", "1.7.6" },   // the protocol level spoken here
            { "features", new Dictionary<string, object> {
                { "featureList", true }, { "sharedPlaylists", false }, { "chat", true }, { "readiness", true },
                { "managedRooms", false }, { "persistentRooms", false }, { "uiMode", "GUI" } } } };
        if (Password != "")   // the protocol asks for MD5
            using (var md5 = MD5.Create())
                hello["password"] = BitConverter.ToString(md5.ComputeHash(Encoding.UTF8.GetBytes(Password))).Replace("-", "").ToLowerInvariant();
        send(Msg("Hello", hello));
    }

    public void SendChat(string text)
    {
        if (!connected || string.IsNullOrEmpty(text)) return;
        string trimmed = text.Trim();
        if (trimmed.Length == 0) return;
        send(Msg("Chat", trimmed));
    }

    public void SetReady(bool ready)
    {
        isReady = ready;
        MemberReady[Name] = ready;
        if (connected)
            send(Msg("Set", Msg("ready", new Dictionary<string, object> {
                { "isReady", ready }, { "manuallyInitiated", true } })));
        Changed();
    }

    public void Receive(Dictionary<string, object> message)
    {
        foreach (var part in message)
        {
            if (part.Key == "Chat")
            {
                ReceiveChat(part.Value);
                continue;
            }
            var body = part.Value as Dictionary<string, object>;
            if (body == null) continue;
            if (part.Key == "Hello")
            {
                connected = true;
                Name = (string)Get(body, "username") ?? Name;
                AnnounceFile();
                if (isReady) SetReady(true);
            }
            else if (part.Key == "List") ReceiveList(body);
            else if (part.Key == "Set")
            {
                ReceiveUsers(Get(body, "user") as Dictionary<string, object>);
                ReceiveReady(Get(body, "ready") as Dictionary<string, object>);
            }
            else if (part.Key == "State") ReceiveState(body);
            else if (part.Key == "Error") throw new PartyException("Server: " + Get(body, "message"));
        }
    }

    void ReceiveChat(object payload)
    {
        var dict = payload as Dictionary<string, object>;
        if (dict != null)
        {
            string who = Get(dict, "username") as string ?? "System";
            string text = Get(dict, "message") as string ?? "";
            if (text.Length > 0) ChatReceived(who, text);
            return;
        }
        string raw = payload as string;
        if (!string.IsNullOrEmpty(raw))
            ChatReceived("Party", raw);
    }

    public void Disconnected()
    {
        connected = synced = adoptNext = unsentChange = unsentSeek = false;
        clientIgnoring = serverIgnoring = 0;
        rtt = averageRtt = 0;
        LastDriftMs = 0;
        Members.Clear();
        MemberReady.Clear();
        NormalSpeed();
        Changed();
        StateUpdated();
    }

    // ---- what happens in the player ----

    public void FileOpened()
    {
        fileJustOpened = true;
        switchedFile = lastDuration > 0;
        ended = synced = false;
        if (switchedFile && isReady) SetReady(false);   // ready for the last video, not for this one
        AnnounceFile();
    }

    public void FileClosed()
    {
        synced = adoptNext = ended = slowed = false;
        LastDriftMs = 0;
        if (connected) send(Msg("Set", Msg("file", null)));
        if (connected) Members[Name] = null;
        Changed();
    }

    public void PlayStateChanged()
    {
        if (!player.Paused) ended = false;
        if (!synced || ended || player.Paused == partyPaused) return;
        if (player.Paused && NearEnd(OwnPosition())) return;
        partyPaused = player.Paused;
        SendChange(false);
    }

    public void Seeked(double position)
    {
        if (!synced || ended || Math.Abs(position - offset - PartyNow) <= UserSeek) return;
        SendChange(true);
    }

    public void ReachedEnd()
    {
        ended = true;
    }

    // ---- what happens in the party ----

    void AnnounceFile()
    {
        if (!connected) return;
        if (player.HasFile)
            // Syncplay's own marker for a private file name; size 0 means "not shared".
            send(Msg("Set", Msg("file", new Dictionary<string, object> {
                { "name", "**Hidden filename**" }, { "duration", player.Duration }, { "size", 0 } })));
        waitingForList = true;
        send(Msg("List", null));
    }

    void ReceiveList(Dictionary<string, object> rooms)
    {
        Members.Clear();
        MemberReady.Clear();
        var users = Get(rooms, room) as Dictionary<string, object>;
        if (users != null)
            foreach (var user in users)
            {
                var info = user.Value as Dictionary<string, object>;
                Members[user.Key] = FileLength(info);
                if (info != null && info.ContainsKey("isReady"))
                    MemberReady[user.Key] = info["isReady"] as bool?;
            }
        if (waitingForList && player.HasFile) StartSync();
        waitingForList = false;
        Changed();
    }

    void ReceiveUsers(Dictionary<string, object> users)
    {
        if (users == null) return;
        foreach (var user in users)
        {
            var info = user.Value as Dictionary<string, object>;
            if (info == null) continue;
            var userRoom = Get(info, "room") as Dictionary<string, object>;
            var what = Get(info, "event") as Dictionary<string, object>;
            if ((what != null && what.ContainsKey("left")) || (userRoom != null && !room.Equals(Get(userRoom, "name"))))
            {
                double? file;
                bool watching = Members.TryGetValue(user.Key, out file) && file != null;
                if (Members.Remove(user.Key))
                    Activity(user.Key + " left");
                MemberReady.Remove(user.Key);
                if (PauseWhenSomeoneLeaves && watching && synced && !partyPaused && user.Key != Name) player.SetPaused(true);
            }
            else
            {
                bool isNew = !Members.ContainsKey(user.Key);
                if (info.ContainsKey("file") || isNew)
                    Members[user.Key] = FileLength(info);
                if (isNew && user.Key != Name)
                    Activity(user.Key + " joined");
            }
        }
        Changed();
    }

    void ReceiveReady(Dictionary<string, object> info)
    {
        string who = info == null ? null : Get(info, "username") as string;
        if (who == null) return;
        bool? before, ready = Get(info, "isReady") as bool?;
        MemberReady.TryGetValue(who, out before);
        MemberReady[who] = ready;
        if (who == Name && ready.HasValue) isReady = ready.Value;   // Syncplay users can mark others ready
        if (ready.HasValue && ready != before && who != Name)
            Activity(who + (ready.Value ? " is ready" : " is not ready"));
        Changed();
    }

    /// Decides who leads: a newcomer follows the party, but the first file (or the next episode) sets the position.
    void StartSync()
    {
        bool othersWatching = Members.Any(m => m.Key != Name && m.Value != null);
        bool nextEpisode = fileJustOpened && switchedFile && PartyNow > lastDuration * NextEpisode;
        bool pause = fileJustOpened;
        fileJustOpened = false;
        lastDuration = player.Duration;
        if (othersWatching && !nextEpisode)
        {
            adoptNext = true;
            return;
        }
        partyPaused = pause || player.Paused;
        synced = true;
        if (player.Paused != partyPaused) player.SetPaused(partyPaused);
        SendChange(true);
    }

    void ReceiveState(Dictionary<string, object> state)
    {
        object echo = null;
        var ping = Get(state, "ping") as Dictionary<string, object>;
        if (ping != null)
        {
            echo = Get(ping, "latencyCalculation");
            double sent = Number(Get(ping, "clientLatencyCalculation"));
            if (sent > 0)
            {
                rtt = Math.Max(0, clock() - sent);
                averageRtt = averageRtt == 0 ? rtt : averageRtt * 0.85 + rtt * 0.15;
                RttHistory.Add(averageRtt * 1000.0);
                if (RttHistory.Count > 40) RttHistory.RemoveAt(0);
            }
        }

        // Both sides number their changes, so a state sent before the other side saw a change is not applied over it.
        var ignoring = Get(state, "ignoringOnTheFly") as Dictionary<string, object>;
        if (ignoring != null)
        {
            if (ignoring.ContainsKey("server"))
            {
                serverIgnoring = (int)Number(ignoring["server"]);
                clientIgnoring = 0;
            }
            else if (ignoring.ContainsKey("client") && (int)Number(ignoring["client"]) == clientIgnoring) clientIgnoring = 0;
        }

        if (clientIgnoring == 0 && unsentChange)
        {
            SendChange(unsentSeek, echo);
            return;
        }
        var play = Get(state, "playstate") as Dictionary<string, object>;
        if (clientIgnoring == 0 && play != null && Get(play, "paused") is bool)
            Follow(Number(Get(play, "position")), (bool)play["paused"], true.Equals(Get(play, "doSeek")), Get(play, "setBy") as string);
        SendState(false, echo);
        StateUpdated();
    }

    void Follow(double position, bool paused, bool seek, string by)
    {
        if (!paused) position += averageRtt / 2;
        partyPosition = position;
        partyPaused = paused;
        partyUpdated = clock();
        if (adoptNext)
        {
            adoptNext = false;
            synced = seek = true;
        }
        if (!synced) return;
        if (NearEnd(position) && (ended || NearEnd(OwnPosition()))) return;
        ended = false;

        double ahead = OwnPosition() - position;
        LastDriftMs = ahead * 1000.0;
        if (clientIgnoring != 0) return;   // the user acted while the player was answering
        bool mine = by == Name;
        bool toggle = player.Paused != paused;
        bool jump = (seek && !mine) || Math.Abs(ahead) > SeekDrift || (toggle && Math.Abs(ahead) > SlowDrift);
        if (jump) SeekPlayer(position);
        if (toggle) player.SetPaused(paused);
        if (jump || paused) NormalSpeed();
        else if (!slowed && !mine && ahead > SlowDrift)
        {
            slowed = true;
            player.SetSpeed(SlowRate);
        }
        else if (slowed && ahead < CaughtUp) NormalSpeed();

        if (by == null || mine) return;
        if (seek)
        {
            player.ShowMessage(by + " is at " + FormatTime(position));
            Activity(by + " jumped to " + FormatTime(position));
        }
        else if (toggle)
        {
            player.ShowMessage(by + (paused ? " paused" : " resumed"));
            Activity(by + (paused ? " paused" : " resumed"));
        }
    }

    void SendChange(bool seek, object echo = null)
    {
        partyPosition = OwnPosition();
        partyUpdated = clock();
        if (clientIgnoring != 0)
        {
            // The server drops a change that overtakes its last answer: wait for that answer, then send where we ended up.
            unsentChange = true;
            unsentSeek |= seek;
            return;
        }
        unsentChange = unsentSeek = false;
        clientIgnoring++;
        SendState(seek, echo, true);
    }

    void SendState(bool seek, object echo, bool change = false)
    {
        var state = new Dictionary<string, object>();
        // Without a file we repeat the party's own position: the server remembers our last one, and would pull
        // everyone back to it when we open a file again.
        if (change || clientIgnoring == 0)
            state["playstate"] = new Dictionary<string, object> {
                { "position", synced && !ended ? OwnPosition() : PartyNow }, { "paused", partyPaused }, { "doSeek", seek } };
        var ping = new Dictionary<string, object> { { "clientLatencyCalculation", clock() }, { "clientRtt", rtt } };
        if (echo != null) ping["latencyCalculation"] = echo;
        state["ping"] = ping;
        var ignoring = new Dictionary<string, object>();
        if (serverIgnoring != 0) ignoring["server"] = serverIgnoring;
        if (clientIgnoring != 0) ignoring["client"] = clientIgnoring;
        if (ignoring.Count > 0) state["ignoringOnTheFly"] = ignoring;
        serverIgnoring = 0;
        send(Msg("State", state));
    }

    void NormalSpeed()
    {
        if (!slowed) return;
        slowed = false;
        player.SetSpeed(1);
    }

    bool NearEnd(double position) { return player.Duration > 0 && position + offset > player.Duration - 1; }

    public static string FormatTime(double seconds)
    {
        return TimeSpan.FromSeconds(Math.Min(seconds, 359999)).ToString(seconds >= 3600 ? @"h\:mm\:ss" : @"m\:ss");
    }

    static double? FileLength(Dictionary<string, object> user)
    {
        var file = user == null ? null : Get(user, "file") as Dictionary<string, object>;
        return file == null || file.Count == 0 ? (double?)null : Number(Get(file, "duration"));
    }

    static object Get(Dictionary<string, object> from, string key)
    {
        object value;
        return from.TryGetValue(key, out value) ? value : null;
    }

    static double Number(object value)
    {
        double number = value is IConvertible && !(value is string) ? Convert.ToDouble(value, CultureInfo.InvariantCulture) : 0;
        return double.IsNaN(number) || double.IsInfinity(number) || number < 0 ? 0 : number;
    }

    static Dictionary<string, object> Msg(string key, object value)
    {
        return new Dictionary<string, object> { { key, value } };
    }
}
