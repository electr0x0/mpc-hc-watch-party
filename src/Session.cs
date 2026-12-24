using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net.Security;
using System.Net.Sockets;
using System.Text;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

enum SessionState { Offline, Connecting, Connected, Retrying }

/// One party at a time: the player, the connection to the server, and the sync logic between them.
class Session
{
    public readonly MpcPlayer Player = new MpcPlayer();
    readonly JavaScriptSerializer json = new JavaScriptSerializer();
    readonly Stopwatch clock = Stopwatch.StartNew();
    TcpClient connection;
    Stream stream;
    double lastHeard;
    bool playerSeen;

    public Party Party { get; private set; }
    public SessionState State { get; private set; }
    public bool Encrypted { get; private set; }
    /// Why the connection is being retried.
    public string Problem { get; private set; }

    public event Action StateChanged = delegate { };
    public event Action<string> Ended = delegate { };

    public Session()
    {
        Player.FileOpened += delegate { if (Party != null) Party.FileOpened(); };
        Player.FileClosed += delegate { if (Party != null) Party.FileClosed(); };
        Player.PlayStateChanged += delegate { if (Party != null) Party.PlayStateChanged(); };
        Player.Seeked += position => { if (Party != null) Party.Seeked(position); };
        Player.ReachedEnd += delegate { if (Party != null) Party.ReachedEnd(); };
        Player.Closed += delegate { if (Party != null) Leave("MPC-HC was closed, so you left the party."); };
    }

    /// Creates the party; subscribe to its events, then call Run.
    public Party Join(string name, string room)
    {
        playerSeen = false;
        return Party = new Party(Player, name, room, Send, () => clock.Elapsed.TotalSeconds);
    }

    public async void Run(string host, int port)
    {
        var mine = Party;
        Enter(SessionState.Connecting);
        while (Party == mine)
        {
            try
            {
                await Talk(mine, host, port);
                Problem = "The connection was lost.";
            }
            catch (PartyException error)
            {
                if (Party == mine) Leave(error.Message);
                return;
            }
            catch (Exception error) { Problem = error.GetBaseException().Message; }
            if (Party != mine) return;
            Disconnect();
            Enter(SessionState.Retrying);
            await Task.Delay(3000);
        }
    }

    async Task Talk(Party mine, string host, int port)
    {
        var client = connection = new TcpClient { NoDelay = true, SendTimeout = 5000 };
        lastHeard = clock.Elapsed.TotalSeconds;
        await client.ConnectAsync(host, port);
        stream = client.GetStream();
        var reader = new StreamReader(stream);
        Send(new { TLS = new { startTLS = "send" } });
        string line = await reader.ReadLineAsync();
        bool encrypted = line != null && line.Contains("\"true\"");
        if (encrypted)
        {
            var secure = new SslStream(stream);
            await secure.AuthenticateAsClientAsync(host);
            stream = secure;
            reader = new StreamReader(stream);
        }
        if (Party != mine) return;
        // Also stops someone on the network from switching encryption off to read it.
        if (!encrypted && mine.Password != "") throw new PartyException("This server has no encryption, so your password was not sent.");
        mine.SendHello();
        while ((line = await reader.ReadLineAsync()) != null && Party == mine)
        {
            if (line == "") continue;
            lastHeard = clock.Elapsed.TotalSeconds;
            var message = json.DeserializeObject(line) as Dictionary<string, object>;
            if (message == null) throw new PartyException("That server does not speak the Syncplay protocol.");
            mine.Receive(message);
            if (message.ContainsKey("Hello") && Party == mine)
            {
                Encrypted = encrypted;
                Enter(SessionState.Connected);
            }
        }
    }

    void Send(object message)
    {
        if (stream == null) return;
        var bytes = Encoding.UTF8.GetBytes(json.Serialize(message) + "\r\n");
        try { stream.Write(bytes, 0, bytes.Length); }
        catch (IOException) { if (connection != null) connection.Close(); }   // the read loop notices and reconnects
        catch (ObjectDisposedException) { }
    }

    /// Call every second.
    public void CheckAlive()
    {
        if (Party == null) return;
        if (playerSeen && !Player.Running) Leave("MPC-HC was closed, so you left the party.");
        // The server speaks every second, so silence means a dead connection.
        else if (connection != null && clock.Elapsed.TotalSeconds - lastHeard > 10) connection.Close();
        playerSeen = Player.Running;
    }

    public void Leave(string reason)
    {
        Disconnect();
        Party = null;
        Enter(SessionState.Offline);
        Ended(reason);
    }

    void Disconnect()
    {
        stream = null;
        if (connection != null) connection.Close();
        connection = null;
        Party.Disconnected();
    }

    void Enter(SessionState state)
    {
        State = state;
        StateChanged();
    }
}
