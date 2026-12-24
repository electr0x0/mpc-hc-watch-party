using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using Microsoft.Win32;
using Forms = System.Windows.Forms;

class Person
{
    public string Initial { get; set; }
    public string Name { get; set; }
    public string Detail { get; set; }
    public bool Ready { get; set; }
    public bool Different { get; set; }
}

class Command
{
    public string Title { get; set; }
    public string Shortcut { get; set; }
    public Action Run;
}

class MainWindow : Window
{
    const string PlayIcon = "\uE768", PauseIcon = "\uE769", NoTime = "0:00";
    static readonly string[] publicServers = { "syncplay.pl:8995", "syncplay.pl:8996", "syncplay.pl:8997", "syncplay.pl:8998", "syncplay.pl:8999" };

    readonly Settings settings;
    readonly Session session = new Session();
    readonly DispatcherTimer tick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
    readonly DispatcherTimer watchdog = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
    readonly DispatcherTimer countdown = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
    readonly DispatcherTimer toastTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3.5) };
    readonly Forms.NotifyIcon tray = new Forms.NotifyIcon();
    List<Command> commands = new List<Command>();
    Window mini;
    bool scrubbing, quitting, everyoneWasReady;
    int secondsLeft;
    string partyCode, serverName;

    readonly FrameworkElement startView, partyView, settingsView, commandView, dropHint, toast, recentRooms, aloneHint, chatHint, transport;
    readonly Grid middle;
    readonly Border peoplePane, chatPane;
    readonly RowDefinition chatRow;
    readonly ColumnDefinition chatColumn;
    readonly TextBox nameBox, codeBox, chatBox, jumpBox, serverBox, commandBox;
    readonly PasswordBox passwordBox;
    readonly TextBlock startMessage, statusText, readyCount, timeText, durationText, hoverText, videoTitle, videoState, toastText,
        partyCodeText, serverInfo, securityInfo, driftInfo, delayInfo, offsetText, serverNote, mpcPath;
    readonly Button readyButton, playButton, backButton, forwardButton, timeButton, showPlayerButton, openButton, statusButton, momentButton;
    readonly Shape statusDot;
    readonly Polyline delayLine;
    readonly Canvas delayChart;
    readonly Slider timeline;
    readonly Popup hoverPopup, statusPopup, jumpPopup;
    readonly ItemsControl people;
    readonly StackPanel chatLines, recentRoomList;
    readonly ScrollViewer chatScroll;
    readonly ListBox commandList;
    readonly CheckBox autoStart;

    MpcPlayer Player { get { return session.Player; } }
    Party Party { get { return session.Party; } }
    bool HasVideo { get { return Player.Running && Player.HasFile; } }

    public MainWindow(Settings settings)
    {
        this.settings = settings;
        Look.Apply(settings.Theme);
        Title = "Watch Party";
        FontFamily = new FontFamily("Segoe UI Variable Text, Segoe UI");
        FontSize = 13;
        UseLayoutRounding = true;
        TextOptions.SetTextFormattingMode(this, TextFormattingMode.Display);
        Width = 860;
        Height = 600;
        MinWidth = 420;
        MinHeight = 580;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        AllowDrop = true;
        Topmost = settings.Topmost;
        Content = Look.Load("MainWindow.xaml");

        Find(out startView, "StartView"); Find(out partyView, "PartyView"); Find(out settingsView, "SettingsView");
        Find(out commandView, "CommandView"); Find(out dropHint, "DropHint"); Find(out toast, "Toast");
        Find(out recentRooms, "RecentRooms"); Find(out aloneHint, "AloneHint"); Find(out chatHint, "ChatHint");
        Find(out middle, "Middle"); Find(out peoplePane, "PeoplePane"); Find(out chatPane, "ChatPane");
        Find(out chatRow, "ChatRow"); Find(out chatColumn, "ChatColumn");
        Find(out nameBox, "NameBox"); Find(out codeBox, "CodeBox"); Find(out chatBox, "ChatBox"); Find(out jumpBox, "JumpBox");
        Find(out serverBox, "ServerBox"); Find(out commandBox, "CommandBox"); Find(out passwordBox, "PasswordBox");
        Find(out startMessage, "StartMessage"); Find(out statusText, "StatusText"); Find(out readyCount, "ReadyCount");
        Find(out timeText, "TimeText"); Find(out durationText, "DurationText"); Find(out hoverText, "HoverText");
        Find(out videoTitle, "VideoTitle"); Find(out videoState, "VideoState"); Find(out transport, "Transport"); Find(out toastText, "ToastText");
        Find(out partyCodeText, "PartyCode"); Find(out serverInfo, "ServerInfo"); Find(out securityInfo, "SecurityInfo");
        Find(out driftInfo, "DriftInfo"); Find(out delayInfo, "DelayInfo"); Find(out offsetText, "OffsetText");
        Find(out serverNote, "ServerNote"); Find(out mpcPath, "MpcPath");
        Find(out readyButton, "ReadyButton"); Find(out playButton, "PlayButton"); Find(out backButton, "BackButton");
        Find(out forwardButton, "ForwardButton"); Find(out timeButton, "TimeButton"); Find(out showPlayerButton, "ShowPlayerButton");
        Find(out openButton, "OpenButton"); Find(out statusButton, "StatusButton"); Find(out momentButton, "MomentButton");
        Find(out statusDot, "StatusDot"); Find(out delayLine, "DelayLine"); Find(out delayChart, "DelayChart"); Find(out timeline, "Timeline");
        Find(out hoverPopup, "HoverPopup"); Find(out statusPopup, "StatusPopup"); Find(out jumpPopup, "JumpPopup");
        Find(out people, "People"); Find(out chatLines, "ChatLines"); Find(out recentRoomList, "RecentRoomList");
        Find(out chatScroll, "ChatScroll"); Find(out commandList, "CommandList"); Find(out autoStart, "AutoStartSwitch");

        WireStart();
        WireParty();
        WireSettings();
        WireCommands();
        WireWindow();
        BuildTray();
        RefreshRecentRooms();
        RefreshPlayback();
    }

    void Find<T>(out T field, string name) where T : class
    {
        field = (T)((FrameworkElement)Content).FindName(name);
        if (field == null) throw new InvalidOperationException("Missing in the layout: " + name);
    }

    void OnClick(string button, Action action)
    {
        ButtonBase found;
        Find(out found, button);
        found.Click += delegate { action(); };
    }

    // ---- start ----

    void WireStart()
    {
        nameBox.Text = settings.Name;
        OnClick("StartButton", () => Join(PartyText.NewCode()));
        OnClick("JoinButton", JoinFromBox);
        OnClick("StartSettings", () => ShowSettings(true));
        codeBox.KeyDown += (s, e) => { if (e.Key == Key.Enter) JoinFromBox(); };
        // A pasted invite has several lines, and the box would keep only the first.
        DataObject.AddPastingHandler(codeBox, (s, e) =>
        {
            string code, server;
            if (!PartyText.ReadInvite(e.DataObject.GetData(DataFormats.UnicodeText) as string, out code, out server)) return;
            e.CancelCommand();
            codeBox.Text = code;
            codeBox.CaretIndex = code.Length;
            if (server == "" || server == settings.Server) return;
            serverBox.Text = settings.Server = server;
            ShowToast("This party is on " + server + ".");
        });
    }

    void JoinFromBox()
    {
        if (codeBox.Text.Trim() == "") StartProblem("Paste the party code your friend sent you.", codeBox);
        else Join(codeBox.Text.Trim());
    }

    void StartProblem(string text, Control field)
    {
        ShowSettings(false);
        startMessage.Text = text;
        startMessage.Visibility = Visible(text != "");
        if (field != null) field.Focus();
    }

    void RefreshRecentRooms()
    {
        recentRoomList.Children.Clear();
        foreach (string room in settings.Rooms)
        {
            string code = room;
            var row = new Button { Content = new TextBlock { Text = code, TextTrimming = TextTrimming.CharacterEllipsis } };
            row.SetResourceReference(StyleProperty, "Row");
            row.Click += delegate { Join(code); };
            recentRoomList.Children.Add(row);
        }
        recentRooms.Visibility = Visible(settings.Rooms.Count > 0);
    }

    void Join(string code)
    {
        string name = nameBox.Text.Trim(), host;
        int port;
        if (name == "") { StartProblem("Enter your name first.", nameBox); return; }
        if (!PartyText.ReadServer(settings.Server, out host, out port)) { StartProblem("The server address in Settings is not valid.", null); return; }
        if (!StartPlayer()) return;
        StartProblem("", null);
        settings.Name = name;
        Settings.Remember(settings.Rooms, code, 5);
        settings.Save();

        partyCode = code;
        serverName = host + ":" + port;
        everyoneWasReady = false;
        chatLines.Children.Clear();
        chatHint.Visibility = Visibility.Visible;
        var party = session.Join(name, code);
        party.Password = settings.Password;
        party.PauseWhenSomeoneLeaves = settings.PauseOnLeave;
        party.Changed += PartyChanged;
        party.Activity += text => AddChatLine(null, text);
        party.ChatReceived += ChatReceived;
        startView.Visibility = Visibility.Collapsed;
        partyView.Visibility = Visibility.Visible;
        session.Run(host, port);
        chatBox.Focus();
    }

    bool StartPlayer()
    {
        if (Player.Running || Player.Starting) return true;
        string exe = PlayerPath();
        if (exe == null && !LocatePlayer()) return false;
        try { Player.Start(PlayerPath()); }
        catch (Win32Exception error)
        {
            ShowToast("MPC-HC did not start: " + error.Message);
            return false;
        }
        return true;
    }

    string PlayerPath() { return File.Exists(settings.MpcPath) ? settings.MpcPath : MpcPlayer.Find(); }

    bool LocatePlayer()
    {
        var dialog = new OpenFileDialog { Title = "Where is MPC-HC?", Filter = "MPC-HC|mpc-hc*.exe" };
        if (dialog.ShowDialog(this) != true) return false;
        settings.MpcPath = dialog.FileName;
        settings.Save();
        ShowPlayerPath();
        return true;
    }

    // ---- party ----

    void WireParty()
    {
        session.StateChanged += PartyChanged;
        session.Ended += reason =>
        {
            ShowMini(false);
            CancelCountdown();
            statusPopup.IsOpen = jumpPopup.IsOpen = false;
            partyView.Visibility = Visibility.Collapsed;
            startView.Visibility = Visibility.Visible;
            RefreshRecentRooms();
            if (!quitting) StartProblem(reason, null);
        };
        Player.FileOpened += PartyChanged;
        Player.FileClosed += PartyChanged;
        Player.PlayStateChanged += RefreshPlayback;

        OnClick("InviteButton", CopyInvite);
        OnClick("LeaveButton", AskToLeave);
        OnClick("MiniButton", () => ShowMini(true));
        OnClick("SettingsButton", () => ShowSettings(true));
        OnClick("StatusButton", () => { RefreshStatus(); statusPopup.IsOpen = true; });
        OnClick("ReadyButton", ToggleReady);
        OnClick("SendButton", SendChat);
        OnClick("MomentButton", AddMoment);
        OnClick("PlayButton", TogglePlay);
        OnClick("BackButton", () => Nudge(-10));
        OnClick("ForwardButton", () => Nudge(10));
        OnClick("ShowPlayerButton", () => Player.FocusWindow());
        OnClick("OpenButton", ShowOpenMenu);
        OnClick("TimeButton", ShowJump);
        OnClick("JumpButton", Jump);
        OnClick("OffsetLess5", () => MoveOffset(-5));
        OnClick("OffsetLess", () => MoveOffset(-0.1));
        OnClick("OffsetMore", () => MoveOffset(0.1));
        OnClick("OffsetMore5", () => MoveOffset(5));
        chatBox.KeyDown += (s, e) => { if (e.Key == Key.Enter) SendChat(); };
        jumpBox.KeyDown += (s, e) => { if (e.Key == Key.Enter) Jump(); };
        autoStart.IsChecked = settings.AutoStart;
        autoStart.Click += delegate
        {
            settings.AutoStart = autoStart.IsChecked == true;
            settings.Save();
            everyoneWasReady = false;
            CancelCountdown();
            CheckEveryoneReady();
        };
        countdown.Tick += delegate { CountDown(); };

        WireTimeline(timeline);
        timeline.MouseMove += (s, e) =>
        {
            double x = e.GetPosition(timeline).X, share = (x - 6) / Math.Max(1, timeline.ActualWidth - 12);
            hoverText.Text = Party.FormatTime(Math.Max(0, Math.Min(1, share)) * timeline.Maximum);
            hoverPopup.HorizontalOffset = x - 20;
            hoverPopup.IsOpen = timeline.IsEnabled;
        };
        timeline.MouseLeave += delegate { hoverPopup.IsOpen = false; };
    }

    /// A drag or click seeks once, when the mouse is released.
    void WireTimeline(Slider slider)
    {
        slider.PreviewMouseLeftButtonDown += delegate { scrubbing = true; };
        slider.PreviewMouseLeftButtonUp += delegate
        {
            if (!scrubbing) return;
            scrubbing = false;
            if (HasVideo) Player.Seek(slider.Value);
        };
        slider.LostMouseCapture += delegate { if (Mouse.LeftButton == MouseButtonState.Released) scrubbing = false; };
        slider.PreviewKeyDown += (s, e) =>
        {
            if (e.Key != Key.Left && e.Key != Key.Right) return;
            Nudge(e.Key == Key.Left ? -10 : 10);
            e.Handled = true;
        };
    }

    void PartyChanged()
    {
        if (Party == null) return;
        var rows = new List<Person>();
        int ready = 0;
        foreach (var member in Party.Members.OrderByDescending(m => m.Key == Party.Name))
        {
            bool? state;
            Party.MemberReady.TryGetValue(member.Key, out state);
            if (state == true) ready++;
            bool different = member.Value != null && HasVideo && Math.Abs(member.Value.Value - Player.Duration) > 2.5;
            string detail = member.Value == null ? "No video open" : different ? "Different length: " + Party.FormatTime(member.Value.Value) :
                state == true ? "Ready" : state == false ? "Not ready" : "Video open";
            rows.Add(new Person { Name = member.Key + (member.Key == Party.Name ? " (you)" : ""), Detail = detail, Ready = state == true, Different = different,
                Initial = member.Key.Length > 0 ? System.Globalization.StringInfo.GetNextTextElement(member.Key).ToUpper() : "?" });
        }
        people.ItemsSource = rows;
        readyCount.Text = rows.Count > 1 ? ready + " of " + rows.Count + " ready" : "";
        aloneHint.Visibility = Visible(rows.Count == 1);
        readyButton.Content = Party.IsReady ? "I'm not ready" : "I'm ready";
        readyButton.SetResourceReference(StyleProperty, Party.IsReady ? "ButtonBase" : "Primary");
        readyButton.HorizontalContentAlignment = HorizontalAlignment.Center;
        readyButton.IsEnabled = session.State == SessionState.Connected;
        CheckEveryoneReady();
        RefreshPlayback();
    }

    void ToggleReady()
    {
        if (Party != null && Party.Connected) Party.SetReady(!Party.IsReady);
    }

    // Counts down once each time everyone becomes ready, so pausing later does not start the video again.
    void CheckEveryoneReady()
    {
        bool everyone = Party != null && Party.EveryoneReady;
        bool now = everyone && !everyoneWasReady;
        everyoneWasReady = everyone;
        if (!everyone) CancelCountdown();
        else if (now && settings.AutoStart && Player.Paused)
        {
            secondsLeft = 4;
            countdown.Start();
            CountDown();
        }
    }

    void CountDown()
    {
        secondsLeft--;
        if (Party == null || !Player.Paused) { CancelCountdown(); return; }
        if (secondsLeft > 0)
        {
            Player.ShowOverVideo("Everyone is ready. Starting in " + secondsLeft);
            RefreshPlayback();
            return;
        }
        CancelCountdown();
        Player.SetPaused(false);
    }

    void CancelCountdown()
    {
        countdown.Stop();
        secondsLeft = 0;
    }

    void TogglePlay()
    {
        if (!HasVideo) return;
        CancelCountdown();
        Player.SetPaused(!Player.Paused);
    }

    void Nudge(double seconds)
    {
        if (HasVideo) SeekTo(Player.GetPosition() + seconds);
    }

    void SeekTo(double seconds)
    {
        if (HasVideo) Player.Seek(Math.Max(0, Math.Min(Player.Duration, seconds)));
    }

    void ShowJump()
    {
        if (!HasVideo) return;
        jumpBox.Text = "";
        jumpPopup.IsOpen = true;
        jumpBox.Focus();
    }

    void Jump()
    {
        double seconds;
        if (!PartyText.ReadTime(jumpBox.Text, out seconds)) { ShowToast("Type a time like 12:30 or 1:02:30."); return; }
        jumpPopup.IsOpen = false;
        SeekTo(seconds);
    }

    void MoveOffset(double by)
    {
        if (Party == null) return;
        Party.Offset = Math.Round(Math.Max(-600, Math.Min(600, Party.Offset + by)), 1);
        RefreshStatus();
    }

    void RefreshPlayback()
    {
        bool video = Party != null && HasVideo;
        playButton.IsEnabled = backButton.IsEnabled = forwardButton.IsEnabled = timeline.IsEnabled = timeButton.IsEnabled = momentButton.IsEnabled = video;
        showPlayerButton.IsEnabled = Player.Running;
        string icon = video && !Player.Paused ? PauseIcon : PlayIcon;
        playButton.Content = icon;
        playButton.ToolTip = (video && !Player.Paused ? "Pause" : "Play") + " (Alt+P)";
        System.Windows.Automation.AutomationProperties.SetName(playButton, video && !Player.Paused ? "Pause" : "Play");
        double position = !video ? 0 : Party.Synced ? Math.Max(0, Math.Min(Player.Duration, Party.Position + Party.Offset)) : timeline.Value;
        if (!scrubbing)
        {
            timeline.Maximum = video ? Math.Max(1, Player.Duration) : 1;
            timeline.Value = position;
        }
        timeText.Text = video ? Party.FormatTime(scrubbing ? timeline.Value : position) : NoTime;
        durationText.Text = video ? Party.FormatTime(Player.Duration) : NoTime;
        videoTitle.Text = !video ? "No video open" : Player.CurrentTitle == "" ? "Untitled video" : Player.CurrentTitle;
        videoState.Text = !video ? "Open the same video as your friends, or drop it here"
            : secondsLeft > 0 ? "Starting in " + secondsLeft
            : Player.Paused ? "Paused" : "Ends at " + DateTime.Now.AddSeconds(Player.Duration - position).ToString("t");
        videoTitle.ToolTip = videoTitle.Text;
        transport.Visibility = showPlayerButton.Visibility = Visible(video);
        openButton.Content = video ? "\uE838" : "Open video";
        openButton.SetResourceReference(StyleProperty, video ? "Icon" : "Primary");
        RefreshStatus();
        RefreshMini(video, icon, position);
    }

    void RefreshStatus()
    {
        if (Party == null) return;
        bool inSync = Party.Synced && HasVideo && !Party.Slowed && Math.Abs(Party.LastDriftMs) <= 150;
        string dot = "TextSoft", text;
        switch (session.State)
        {
            case SessionState.Connecting: text = "Connecting\u2026"; break;
            case SessionState.Retrying: text = "Reconnecting\u2026"; dot = "Warn"; break;
            default:
                text = !HasVideo ? "Connected" : inSync ? "In sync" : "Catching up";
                if (HasVideo) dot = inSync ? "Sync" : "Warn";
                break;
        }
        statusText.Text = text;
        statusDot.SetResourceReference(Shape.FillProperty, dot);
        if (!statusPopup.IsOpen) return;

        bool connected = session.State == SessionState.Connected;
        partyCodeText.Text = partyCode;
        serverInfo.Text = serverName;
        securityInfo.Text = connected ? (session.Encrypted ? "Encrypted" : "Not encrypted") : session.State == SessionState.Retrying ? session.Problem : text;
        securityInfo.TextWrapping = TextWrapping.Wrap;
        securityInfo.MaxWidth = 180;
        driftInfo.Text = connected && Party.Synced && !Player.Paused ? Math.Abs(Math.Round(Party.LastDriftMs)) + " ms " + (Party.LastDriftMs < 0 ? "behind" : "ahead") : "\u2013";
        delayInfo.Text = connected && Party.RttHistory.Count > 0 ? Math.Round(Party.RttMs) + " ms" : "\u2013";
        offsetText.Text = Party.Offset.ToString("+0.0;\u22120.0;0.0") + " s";
        DrawDelay(Party.RttHistory);
    }

    void DrawDelay(List<double> history)
    {
        double width = delayChart.ActualWidth > 0 ? delayChart.ActualWidth : 256, top = Math.Max(100, history.Count > 0 ? history.Max() : 0);
        var points = new PointCollection();
        for (int i = 0; i < history.Count; i++)
            points.Add(new Point(width * i / Math.Max(1, history.Count - 1), delayChart.Height - 2 - history[i] / top * (delayChart.Height - 4)));
        delayLine.Points = points;
    }

    void AskToLeave()
    {
        if (Party == null) return;
        if (settings.ConfirmLeave && MessageBox.Show(this, "Leave this party? The others can keep watching.", "Watch Party", MessageBoxButton.OKCancel) != MessageBoxResult.OK) return;
        if (Party != null) session.Leave("");
    }

    void CopyInvite()
    {
        if (Party == null) return;
        try { Clipboard.SetText(PartyText.Invite(partyCode, serverName)); }
        catch (COMException) { ShowToast("Another app is using the clipboard. Try again."); return; }
        ShowToast(settings.Password == "" ? "Invite copied. Paste it to your friends." : "Invite copied. Your friends also need the server password.");
    }

    // ---- video files ----

    void ShowOpenMenu()
    {
        var menu = new ContextMenu { PlacementTarget = openButton, Placement = PlacementMode.Top };
        AddItem(menu, "Choose a file\u2026", "Ctrl+O", ChooseVideo);
        var recent = settings.Files.Where(File.Exists).ToList();
        if (recent.Count > 0) menu.Items.Add(new Separator());
        foreach (string file in recent)
        {
            string path = file;
            AddItem(menu, System.IO.Path.GetFileName(path), "", () => OpenVideo(path));
        }
        if (recent.Count > 0)
        {
            menu.Items.Add(new Separator());
            AddItem(menu, "Clear recent videos", "", () => { settings.Files.Clear(); settings.Save(); });
        }
        menu.IsOpen = true;
    }

    static void AddItem(ItemsControl menu, string title, string shortcut, Action action)
    {
        var item = new MenuItem { Header = title, InputGestureText = shortcut };
        item.Click += delegate { action(); };
        menu.Items.Add(item);
    }

    void ChooseVideo()
    {
        var dialog = new OpenFileDialog { Title = "Open a video", Filter = "Videos|*.mkv;*.mp4;*.avi;*.mov;*.webm;*.m4v;*.wmv;*.flv;*.ts;*.m2ts;*.mpg|All files|*.*" };
        if (dialog.ShowDialog(this) == true) OpenVideo(dialog.FileName);
    }

    void OpenVideo(string path)
    {
        if (!StartPlayer()) return;
        Player.OpenFile(path);
        Settings.Remember(settings.Files, path, 8);
        settings.Save();
    }

    // ---- chat ----

    void SendChat()
    {
        if (Party == null || chatBox.Text.Trim() == "") return;
        if (!Party.Connected) { ShowToast("Not connected. Your message was not sent."); return; }
        Party.SendChat(chatBox.Text);   // the server sends it back to everyone, us included
        chatBox.Clear();
    }

    void AddMoment()
    {
        if (Party == null || !HasVideo) return;
        chatBox.Text = (chatBox.Text.TrimEnd() + " " + Party.FormatTime(Party.Position)).TrimStart() + " ";
        chatBox.CaretIndex = chatBox.Text.Length;
        chatBox.Focus();
    }

    void ChatReceived(string who, string text)
    {
        AddChatLine(who, text);
        if (settings.ChatOverVideo && who != Party.Name) Player.ShowOverVideo(who + ": " + text);
    }

    /// who is null for things that happened, such as someone joining.
    void AddChatLine(string who, string text)
    {
        chatHint.Visibility = Visibility.Collapsed;
        bool atEnd = chatScroll.VerticalOffset >= chatScroll.ScrollableHeight - 4;
        var last = chatLines.Children.Count == 0 ? null : (TextBlock)chatLines.Children[chatLines.Children.Count - 1];
        string time = DateTime.Now.ToString("t");
        if (who != null && (last == null || !who.Equals(last.Tag)))
        {
            var head = new TextBlock { Tag = who, Margin = new Thickness(0, 10, 0, 1) };
            head.Inlines.Add(new Run(who) { FontWeight = FontWeights.SemiBold });
            var when = new Run("  " + time) { FontSize = 11 };
            when.SetResourceReference(TextElement.ForegroundProperty, "TextSoft");
            head.Inlines.Add(when);
            chatLines.Children.Add(head);
        }
        var line = new TextBlock { Tag = who, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, who == null ? 8 : 1, 0, 1) };
        if (who == null)
        {
            line.Text = text + "  " + time;
            line.FontSize = 12;
            line.SetResourceReference(TextBlock.ForegroundProperty, "TextSoft");
        }
        else AddTextWithTimes(line, text);
        chatLines.Children.Add(line);
        if (chatLines.Children.Count > 400) chatLines.Children.RemoveAt(0);
        if (atEnd) chatScroll.ScrollToEnd();
    }

    void AddTextWithTimes(TextBlock line, string text)
    {
        int done = 0;
        foreach (Match match in PartyText.Time.Matches(text))
        {
            double seconds;
            PartyText.ReadTime(match.Value, out seconds);
            line.Inlines.Add(text.Substring(done, match.Index - done));
            var link = new Hyperlink(new Run(match.Value)) { ToolTip = "Jump here with everyone" };
            link.SetResourceReference(TextElement.ForegroundProperty, "Text");
            link.Click += delegate { if (Party != null) SeekTo(seconds + Party.Offset); };
            line.Inlines.Add(link);
            done = match.Index + match.Length;
        }
        line.Inlines.Add(text.Substring(done));
    }

    // ---- settings ----

    void WireSettings()
    {
        OnClick("SettingsBack", () => ShowSettings(false));
        OnClick("LocateButton", () => LocatePlayer());
        foreach (string theme in new[] { "System", "Light", "Dark" })
        {
            string id = theme.ToLowerInvariant();
            RadioButton choice;
            Find(out choice, "Theme" + theme);
            choice.IsChecked = settings.Theme == id;
            choice.Checked += delegate { settings.Theme = id; Look.Apply(id); settings.Save(); };
        }
        Switch("TopmostSwitch", settings.Topmost, on => Topmost = settings.Topmost = on);
        Switch("TraySwitch", settings.Tray, on => settings.Tray = on);
        Switch("MessagesSwitch", settings.PlayerMessages, on => Player.ShowOsd = settings.PlayerMessages = on);
        Switch("ChatOverSwitch", settings.ChatOverVideo, on => settings.ChatOverVideo = on);
        Switch("ConfirmSwitch", settings.ConfirmLeave, on => settings.ConfirmLeave = on);
        Switch("PauseSwitch", settings.PauseOnLeave, on =>
        {
            settings.PauseOnLeave = on;
            if (Party != null) Party.PauseWhenSomeoneLeaves = on;
        });
        Player.ShowOsd = settings.PlayerMessages;
        serverBox.Text = settings.Server;
        passwordBox.Password = settings.Password;
        OnClick("ServerPresets", () =>
        {
            var menu = new ContextMenu { PlacementTarget = serverBox, Placement = PlacementMode.Bottom };
            foreach (string preset in publicServers)
            {
                string address = preset;
                AddItem(menu, address, "", () => serverBox.Text = address);
            }
            menu.IsOpen = true;
        });
        TextBlock version;
        Find(out version, "VersionText");
        version.Text = "Watch Party " + Assembly.GetExecutingAssembly().GetName().Version.ToString(3);
        SystemEvents.UserPreferenceChanged += (s, e) =>
        {
            if (settings.Theme == "system") Dispatcher.BeginInvoke(new Action(() => Look.Apply("system")));
        };
    }

    void Switch(string name, bool on, Action<bool> set)
    {
        CheckBox box;
        Find(out box, name);
        box.IsChecked = on;
        box.Click += delegate { set(box.IsChecked == true); settings.Save(); };
    }

    void ShowSettings(bool show)
    {
        bool shown = settingsView.Visibility == Visibility.Visible;
        if (show == shown) return;
        settingsView.Visibility = Visible(show);
        if (show)
        {
            serverNote.Text = "Where everyone meets. Friends in the same party need the same one." +
                (Party == null ? "" : " Changes apply to the next party you join.");
            ShowPlayerPath();
            return;
        }
        settings.Server = serverBox.Text.Trim() == "" ? publicServers[4] : serverBox.Text.Trim();
        serverBox.Text = settings.Server;
        settings.Password = passwordBox.Password;
        settings.Save();
    }

    void ShowPlayerPath()
    {
        mpcPath.Text = PlayerPath() ?? "Not found on this PC";
        mpcPath.ToolTip = mpcPath.Text;
    }

    // ---- commands and shortcuts ----

    void WireCommands()
    {
        commandBox.TextChanged += delegate { FilterCommands(); };
        commandBox.PreviewKeyDown += (s, e) =>
        {
            int move = e.Key == Key.Down ? 1 : e.Key == Key.Up ? -1 : 0;
            if (move != 0 && commandList.Items.Count > 0)
            {
                commandList.SelectedIndex = Math.Max(0, Math.Min(commandList.Items.Count - 1, commandList.SelectedIndex + move));
                commandList.ScrollIntoView(commandList.SelectedItem);
            }
            if (e.Key == Key.Enter) RunCommand();
            e.Handled = move != 0 || e.Key == Key.Enter;
        };
        commandList.PreviewMouseLeftButtonUp += (s, e) =>
        {
            var item = ItemsControl.ContainerFromElement(commandList, (DependencyObject)e.OriginalSource) as ListBoxItem;
            if (item == null) return;
            commandList.SelectedItem = item.Content;
            RunCommand();
        };
        FrameworkElement shade;
        Find(out shade, "CommandShade");
        shade.MouseDown += delegate { ShowCommands(false); };
    }

    List<Command> Commands()
    {
        var list = new List<Command>();
        Action<string, string, Action> add = (title, shortcut, run) => list.Add(new Command { Title = title, Shortcut = shortcut, Run = run });
        if (Party != null)
        {
            if (HasVideo)
            {
                add(Player.Paused ? "Play" : "Pause", "Alt+P", TogglePlay);
                add("Back 10 seconds", "Alt+Left", () => Nudge(-10));
                add("Forward 10 seconds", "Alt+Right", () => Nudge(10));
                add("Back 30 seconds", "", () => Nudge(-30));
                add("Forward 30 seconds", "", () => Nudge(30));
                add("Jump to a time", "Ctrl+J", ShowJump);
                add("Add the current time to chat", "Ctrl+T", AddMoment);
            }
            add(Party.IsReady ? "Mark me as not ready" : "Mark me as ready", "Alt+R", ToggleReady);
            add("Copy invite", "Alt+C", CopyInvite);
            add("Mini player", "Alt+M", () => ShowMini(true));
            add("Show MPC-HC", "", () => Player.FocusWindow());
            add("Leave the party", "", AskToLeave);
        }
        else add("Start a party", "", () => Join(PartyText.NewCode()));
        add("Open a video", "Ctrl+O", ChooseVideo);
        add("Settings", "Ctrl+,", () => ShowSettings(true));
        return list;
    }

    void ShowCommands(bool show)
    {
        commandView.Visibility = Visible(show);
        if (!show) return;
        commands = Commands();
        commandBox.Text = "";
        FilterCommands();
        commandBox.Focus();
    }

    void FilterCommands()
    {
        string[] words = commandBox.Text.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
        commandList.ItemsSource = commands.Where(c => words.All(w => c.Title.IndexOf(w, StringComparison.CurrentCultureIgnoreCase) >= 0)).ToList();
        commandList.SelectedIndex = 0;
    }

    void RunCommand()
    {
        var command = commandList.SelectedItem as Command;
        if (command == null) return;
        ShowCommands(false);
        command.Run();
    }

    void Shortcut(object sender, KeyEventArgs e)
    {
        var modifiers = Keyboard.Modifiers;
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        Action action = null;
        if (modifiers == ModifierKeys.Control)
        {
            if (key == Key.K) action = () => ShowCommands(commandView.Visibility != Visibility.Visible);
            else if (key == Key.OemComma) action = () => ShowSettings(settingsView.Visibility != Visibility.Visible);
            else if (key == Key.O) action = ChooseVideo;
            else if (key == Key.J && Party != null) action = ShowJump;
            else if (key == Key.T && Party != null) action = AddMoment;
        }
        else if (modifiers == ModifierKeys.Alt && Party != null)
        {
            if (key == Key.P) action = TogglePlay;
            else if (key == Key.Left) action = () => Nudge(-10);
            else if (key == Key.Right) action = () => Nudge(10);
            else if (key == Key.R) action = ToggleReady;
            else if (key == Key.C) action = CopyInvite;
            else if (key == Key.M) action = () => ShowMini(mini == null);
        }
        else if (key == Key.Escape && modifiers == ModifierKeys.None)
        {
            if (commandView.Visibility == Visibility.Visible) action = () => ShowCommands(false);
            else if (settingsView.Visibility == Visibility.Visible) action = () => ShowSettings(false);
        }
        if (action == null) return;
        e.Handled = true;
        action();
    }

    // ---- mini player ----

    Slider miniTimeline;
    Button miniPlay;
    TextBlock miniTime;
    Shape miniDot;

    void ShowMini(bool show)
    {
        if (show == (mini != null) || (show && Party == null)) return;
        if (!show)
        {
            var closing = mini;
            mini = null;
            closing.Close();
            if (quitting) return;
            Show();
            Activate();
            return;
        }
        var content = (FrameworkElement)Look.Load("MiniWindow.xaml");
        mini = new Window
        {
            Title = "Watch Party", Content = content, Width = 420, Height = 52, WindowStyle = WindowStyle.None, ResizeMode = ResizeMode.NoResize,
            AllowsTransparency = true, Background = Brushes.Transparent, Topmost = true, ShowInTaskbar = true, FontFamily = FontFamily, FontSize = FontSize,
            UseLayoutRounding = true, Icon = Icon, Left = Left + (ActualWidth - 420) / 2, Top = Top + 40
        };
        miniTimeline = (Slider)content.FindName("MiniTimeline");
        miniPlay = (Button)content.FindName("MiniPlay");
        miniTime = (TextBlock)content.FindName("MiniTime");
        miniDot = (Shape)content.FindName("MiniDot");
        miniPlay.Click += delegate { TogglePlay(); };
        ((Button)content.FindName("MiniExpand")).Click += delegate { ShowMini(false); };
        WireTimeline(miniTimeline);
        mini.MouseLeftButtonDown += (s, e) => { if (e.ButtonState == MouseButtonState.Pressed) mini.DragMove(); };
        mini.PreviewKeyDown += Shortcut;
        mini.Closed += delegate { if (mini != null) ShowMini(false); };   // Alt+F4 goes back to the full window
        RefreshPlayback();
        mini.Show();
        Hide();
    }

    void RefreshMini(bool video, string icon, double position)
    {
        if (mini == null) return;
        miniPlay.IsEnabled = miniTimeline.IsEnabled = video;
        miniPlay.Content = icon;
        miniPlay.ToolTip = playButton.ToolTip;
        miniDot.Fill = statusDot.Fill;
        miniDot.ToolTip = statusText.Text;
        if (!scrubbing)
        {
            miniTimeline.Maximum = timeline.Maximum;
            miniTimeline.Value = position;
        }
        miniTime.Text = timeText.Text + " / " + durationText.Text;
    }

    // ---- window ----

    void WireWindow()
    {
        tick.Tick += delegate { if (Party != null) RefreshPlayback(); };
        watchdog.Tick += delegate { session.CheckAlive(); };
        toastTimer.Tick += delegate { toastTimer.Stop(); toast.Visibility = Visibility.Collapsed; };
        tick.Start();
        watchdog.Start();
        PreviewKeyDown += Shortcut;
        SourceInitialized += delegate { Look.TitleBar(this); };
        SizeChanged += delegate { Arrange(); };
        DragEnter += (s, e) => dropHint.Visibility = Visible(DroppedFile(e) != null);
        DragOver += (s, e) => { e.Effects = DroppedFile(e) != null ? DragDropEffects.Copy : DragDropEffects.None; e.Handled = true; };
        DragLeave += delegate { dropHint.Visibility = Visibility.Collapsed; };
        Drop += (s, e) =>
        {
            dropHint.Visibility = Visibility.Collapsed;
            if (DroppedFile(e) != null) OpenVideo(DroppedFile(e));
        };
        if (Application.Current != null) Application.Current.SessionEnding += delegate { quitting = true; };
        StateChanged += delegate { if (WindowState == WindowState.Minimized && settings.Tray) Hide(); };
        Closing += (s, e) =>
        {
            if (settings.Tray && !quitting)
            {
                e.Cancel = true;
                Hide();
                tray.ShowBalloonTip(2000, "Watch Party", "Still running. Quit from this icon.", Forms.ToolTipIcon.None);
                return;
            }
            quitting = true;
            ShowSettings(false);
            if (Party != null) session.Leave("");
            tray.Dispose();
        };
    }

    // Side by side when there is room, stacked beside a player when there is not.
    void Arrange()
    {
        bool stacked = ActualWidth < 700;
        chatColumn.Width = new GridLength(stacked ? 0 : 6, GridUnitType.Star);
        chatRow.Height = new GridLength(stacked ? 1 : 0, GridUnitType.Star);
        Grid.SetColumn(chatPane, stacked ? 0 : 1);
        Grid.SetRow(chatPane, stacked ? 1 : 0);
        DockPanel.SetDock(readyButton, stacked ? Dock.Right : Dock.Bottom);
        readyButton.Margin = stacked ? new Thickness(14, 0, 0, 0) : new Thickness(0, 8, 0, 0);
        peoplePane.Margin = stacked ? new Thickness(0, 0, 0, 6) : new Thickness(0, 0, 6, 0);
        chatPane.Margin = stacked ? new Thickness(0, 6, 0, 0) : new Thickness(6, 0, 0, 0);
    }

    static string DroppedFile(DragEventArgs e)
    {
        var files = e.Data.GetData(DataFormats.FileDrop) as string[];
        return files != null && files.Length > 0 && File.Exists(files[0]) ? files[0] : null;
    }

    void BuildTray()
    {
        tray.Icon = System.Drawing.Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
        tray.Text = "Watch Party";
        var menu = tray.ContextMenuStrip = new Forms.ContextMenuStrip();
        menu.Items.Add("Open Watch Party", null, delegate { Restore(); });
        menu.Items.Add("Play or pause", null, delegate { if (Party != null) TogglePlay(); });
        menu.Items.Add("Ready or not ready", null, delegate { ToggleReady(); });
        menu.Items.Add("Copy invite", null, delegate { CopyInvite(); });
        menu.Items.Add(new Forms.ToolStripSeparator());
        menu.Items.Add("Quit", null, delegate { quitting = true; ShowMini(false); Close(); });
        tray.MouseClick += (s, e) => { if (e.Button == Forms.MouseButtons.Left) Restore(); };
        tray.Visible = true;
    }

    void Restore()
    {
        ShowMini(false);
        Show();
        WindowState = WindowState.Normal;
        Activate();
    }

    void ShowToast(string text)
    {
        toastText.Text = text;
        toast.Visibility = Visibility.Visible;
        toastTimer.Stop();
        toastTimer.Start();
    }

    static Visibility Visible(bool visible) { return visible ? Visibility.Visible : Visibility.Collapsed; }
}
