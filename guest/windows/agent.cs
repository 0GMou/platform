// Answers the application from inside a machine with Windows, without using its network. It does the same
// as agent.py in the others: it gives facts and runs what it is told to, and the application decides
// whether a result is right. It also takes the terminal of the learner to the SSH server that is only for
// that.
//
// The machine compiles it in its first start with the compiler that every Windows has, which only knows
// version 5 of the language.
using System;
using System.Collections;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Diagnostics.Eventing.Reader;
using System.IO;
using System.IO.Ports;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;
using Microsoft.Win32;
using Facts = System.Collections.Generic.Dictionary<string, object>;

class Agent : ServiceBase
{
    const int OutputLimit = 1024 * 1024;
    const int FileLimit = 8 * 1024 * 1024;
    static readonly UTF8Encoding Utf8 = new UTF8Encoding(false);
    static readonly string Folder = AppDomain.CurrentDomain.BaseDirectory;
    static Facts settings;
    static string boot;
    static Access access;
    // How the application gets here where there is no internal channel: by a card that only leads to it.
    static Facts way;
    static Lease lease;

    static void Main()
    {
        Run(new Agent());
    }

    protected override void OnStart(string[] arguments)
    {
        settings = Json().Deserialize<Facts>(File.ReadAllText(Path.Combine(Folder, "agent.json")));
        boot = Boot();
        object found;
        if (settings.TryGetValue("way", out found) && found != null)
        {
            way = (Facts)found;
            Begin(KeepOpen);
        }
        lease = new Lease(settings["lease"] == null ? 0 : Number(settings, "lease"));
        access = new Access(Number(settings, "access-port"), Folder);
        Listen(Number(settings, "agent-port"), Attend);
        if (settings["line"] != null) Begin(() => Line.Carry(Text(settings, "line")));
    }

    protected override void OnStop()
    {
        access.Close();
    }

    static JavaScriptSerializer Json()
    {
        return new JavaScriptSerializer { MaxJsonLength = int.MaxValue };
    }

    static string Text(Facts facts, string name)
    {
        object value;
        return facts.TryGetValue(name, out value) && value != null ? value.ToString() : null;
    }

    static int Number(Facts facts, string name)
    {
        return Convert.ToInt32(facts[name]);
    }

    static bool Is(Facts facts, string name)
    {
        return Text(facts, name) == "True";
    }

    // Changes with every start: what it is written in does not outlive the memory of the machine.
    static string Boot()
    {
        using (var key = Registry.LocalMachine.CreateSubKey(
            @"SOFTWARE\" + settings["name"] + @"\Boot", RegistryKeyPermissionCheck.ReadWriteSubTree,
            RegistryOptions.Volatile))
        {
            if (key.GetValue("id") == null) key.SetValue("id", Guid.NewGuid().ToString());
            return (string)key.GetValue("id");
        }
    }

    // The internal channel.

    // Only the computer that runs the machine can connect with who listens like this.
    static readonly Guid Parent = new Guid("a42e7cda-d03f-480c-9cc2-a4de20abb878");

    // Address in the channel of Hyper-V. A port is the first part of a fixed identifier.
    class Place : EndPoint
    {
        const int Size = 36;
        readonly byte[] content = new byte[Size];

        public Place(Guid machine, int port)
        {
            machine.ToByteArray().CopyTo(content, 4);
            new Guid(port, unchecked((short)0xfacb), 0x11e6, 0xbd, 0x58, 0x64, 0x00, 0x6a, 0x79, 0x86, 0xd3)
                .ToByteArray().CopyTo(content, 20);
        }

        public override AddressFamily AddressFamily { get { return (AddressFamily)34; } }

        public override SocketAddress Serialize()
        {
            var address = new SocketAddress(AddressFamily, Size);
            for (var index = 2; index < Size; index++) address[index] = content[index];
            return address;
        }

        public override EndPoint Create(SocketAddress address)
        {
            var place = new Place(Guid.Empty, 0);
            for (var index = 2; index < Size; index++) place.content[index] = address[index];
            return place;
        }
    }

    static void Listen(int port, Action<Socket> attend)
    {
        if (settings["line"] != null)
        {
            Line.Programs[port] = attend;
            return;
        }
        var from = way == null ? null : IPAddress.Parse(Text(way, "from"));
        var listener = way == null
            ? new Socket((AddressFamily)34, SocketType.Stream, (ProtocolType)1)
            : new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
        if (way == null) listener.Bind(new Place(Parent, port));
        else listener.Bind(new IPEndPoint(IPAddress.Any, port + Number(way, "shift")));
        listener.Listen(16);
        Begin(() =>
        {
            while (true)
            {
                var connection = listener.Accept();
                Begin(() =>
                {
                    using (connection)
                    {
                        if (from != null && !((IPEndPoint)connection.RemoteEndPoint).Address.Equals(from)) return;
                        attend(connection);
                    }
                });
            }
        });
    }

    // Takes to a program of the machine what the application says through Proxmox, which can only talk with
    // what it believes to be the agent of QEMU. It does the same as line.py in the others, by a serial port,
    // because that is what Windows has a driver for.
    static class Line
    {
        // What is given at once. The port is slow, and Proxmox does not wait for long.
        const int Chunk = 32 * 1024;
        // A conversation that nobody listens to anymore. Whoever has one open asks much more often.
        static readonly TimeSpan Silence = TimeSpan.FromSeconds(60);
        public static readonly Dictionary<int, Action<Socket>> Programs = new Dictionary<int, Action<Socket>>();
        static readonly Dictionary<int, Conversation> lines = new Dictionary<int, Conversation>();

        // Its answer waits until it is asked for.
        class Conversation
        {
            public readonly Socket Program;
            public readonly Stopwatch Heard = Stopwatch.StartNew();
            readonly MemoryStream waiting = new MemoryStream();
            bool isOver;

            public Conversation(int port)
            {
                Program = Join(Programs[port]);
                Begin(Hear);
            }

            void Hear()
            {
                var content = new byte[65536];
                while (true)
                {
                    int size;
                    try { size = Program.Receive(content); }
                    catch (SocketException) { size = 0; }
                    catch (ObjectDisposedException) { size = 0; }
                    lock (waiting)
                    {
                        waiting.Write(content, 0, size);
                        isOver = size == 0;
                        if (isOver) return;
                        // Without this, a program that says a lot would fill the memory.
                        while (waiting.Length >= 4 * content.Length) Monitor.Wait(waiting);
                    }
                }
            }

            public byte[] Read(out bool hasEnded)
            {
                lock (waiting)
                {
                    Heard.Restart();
                    var all = waiting.ToArray();
                    var content = all.Take(Chunk).ToArray();
                    waiting.SetLength(0);
                    waiting.Write(all, content.Length, all.Length - content.Length);
                    Monitor.PulseAll(waiting);
                    hasEnded = isOver && waiting.Length == 0;
                    return content;
                }
            }

            public void Close()
            {
                Program.Close();
                lock (waiting)
                {
                    waiting.SetLength(0);
                    Monitor.PulseAll(waiting);
                }
            }
        }

        // The two ends of a connection inside this program. Nobody else can take the other one.
        static Socket Join(Action<Socket> attend)
        {
            var near = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
            using (var listener = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp))
            {
                listener.Bind(new IPEndPoint(IPAddress.Loopback, 0));
                listener.Listen(16);
                near.Connect(listener.LocalEndPoint);
                var far = listener.Accept();
                while (!far.RemoteEndPoint.Equals(near.LocalEndPoint))
                {
                    far.Close();
                    far = listener.Accept();
                }
                Begin(() => { using (far) attend(far); });
            }
            return near;
        }

        public static void Carry(string name)
        {
            while (true)
            {
                try
                {
                    using (var port = new SerialPort(name, 115200) { ReadBufferSize = 1024 * 1024, ReadTimeout = 1000 })
                    {
                        port.Open();
                        Attend(port);
                    }
                }
                catch (Exception error) { Complain(error); }
                Thread.Sleep(5000);
            }
        }

        static void Attend(SerialPort port)
        {
            var content = new byte[65536];
            var message = new List<byte>();
            while (true)
            {
                var size = 0;
                try { size = port.Read(content, 0, content.Length); }
                catch (System.TimeoutException) { }
                foreach (var pair in lines.Where(pair => pair.Value.Heard.Elapsed > Silence).ToArray()) End(pair.Key);
                for (var index = 0; index < size; index++)
                {
                    // This byte begins a conversation, whatever was left of the previous one.
                    if (content[index] == 0xff) message.Clear();
                    else if (content[index] != '\n') message.Add(content[index]);
                    else
                    {
                        var order = Utf8.GetString(message.ToArray()).Trim();
                        message.Clear();
                        var said = order == "" ? null : Answer(order);
                        if (said == null) continue;
                        var start = order.Contains("guest-sync-delimited") ? new byte[] { 0xff } : new byte[0];
                        said = start.Concat(said).ToArray();
                        port.Write(said, 0, said.Length);
                    }
                }
            }
        }

        static byte[] Answer(string message)
        {
            object said;
            try
            {
                var order = Json().Deserialize<Facts>(message);
                var name = Text(order, "execute");
                var request = order.ContainsKey("arguments") ? (Facts)order["arguments"] : new Facts();
                if (name == "guest-shutdown")
                {
                    Power(Text(request, "mode") == "reboot" ? "restart" : "off");
                    return null;
                }
                said = new Facts { { "return", Do(name, request) } };
            }
            catch (Exception error)
            {
                said = new Facts { { "error", new Facts { { "class", "GenericError" }, { "desc", error.GetType().Name + ": " + error.Message } } } };
            }
            return Utf8.GetBytes(Json().Serialize(said) + "\n");
        }

        static object Do(string name, Facts request)
        {
            switch (name)
            {
                case "guest-ping": return new Facts();
                case "guest-sync":
                case "guest-sync-delimited": return request["id"];
                case "guest-info":
                    var known = new[] { "guest-ping", "guest-sync", "guest-sync-delimited", "guest-info", "guest-fsfreeze-status", "guest-exec", "guest-exec-status", "guest-shutdown" };
                    return new Facts { { "version", "0" }, { "supported_commands", known.Select(one => new Facts {
                        { "name", one }, { "enabled", true }, { "success-response", true } }).ToArray() } };
                case "guest-fsfreeze-status": return "thawed";
                case "guest-exec": return Execute(request);
                case "guest-exec-status": return State(Number(request, "pid"));
                default: throw new NotSupportedException(name);
            }
        }

        static Facts Execute(Facts request)
        {
            object more;
            var parts = request.TryGetValue("arg", out more) ? ((IEnumerable)more).Cast<object>().Select(part => part.ToString()).ToArray() : new string[0];
            var number = int.Parse(parts[0]);
            var action = Text(request, "path");
            if (action == "open") lines[number] = new Conversation(int.Parse(parts[1]));
            else if (action == "close") End(number);
            else
            {
                var line = lines[number];
                line.Heard.Restart();
                if (action == "end") line.Program.Shutdown(SocketShutdown.Send);
                else if (action == "write") line.Program.Send(Convert.FromBase64String(Utf8.GetString(Convert.FromBase64String(Text(request, "input-data")))));
                else throw new NotSupportedException(action);
            }
            return new Facts { { "pid", number } };
        }

        static Facts State(int number)
        {
            bool isOver;
            var content = lines[number].Read(out isOver);
            // Proxmox takes out one of the two, and what is left has to be text.
            var said = Convert.ToBase64String(Utf8.GetBytes(Convert.ToBase64String(content)));
            var facts = new Facts { { "exited", isOver }, { "out-data", said } };
            if (isOver)
            {
                facts["exitcode"] = 0;
                End(number);
            }
            return facts;
        }

        static void End(int number)
        {
            lines[number].Close();
            lines.Remove(number);
        }
    }

    // Turns the machine off when nobody uses it: the computer of the learner could have been turned off
    // without time to do it.
    class Lease
    {
        readonly TimeSpan limit;
        // It does not count the time in which the machine is stopped or saved.
        readonly Stopwatch unused = Stopwatch.StartNew();
        int busy;
        bool isHeld;

        public Lease(int seconds)
        {
            limit = TimeSpan.FromSeconds(seconds);
            if (seconds > 0) Begin(Watch);
        }

        public void Enter()
        {
            lock (unused)
            {
                busy++;
                isHeld = false;
            }
        }

        public void Leave()
        {
            lock (unused)
            {
                busy--;
                unused.Restart();
            }
        }

        // The learner wants it on whatever happens. It lasts until the application uses it again.
        public void Hold()
        {
            lock (unused) isHeld = true;
        }

        void Watch()
        {
            while (true)
            {
                Thread.Sleep(10000);
                lock (unused)
                {
                    if (busy > 0 || isHeld || unused.Elapsed < limit) continue;
                    unused.Restart();
                }
                Power("off");
            }
        }
    }

    // The firewall lets the application in. What the learner does with its rules can take this one away.
    static void KeepOpen()
    {
        const string rules = @"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";
        var name = settings["name"] + "-agent";
        var rule = "advfirewall firewall add rule name=" + name + " dir=in action=allow protocol=tcp remoteip=" + Text(way, "from")
            + " program=\"" + Process.GetCurrentProcess().MainModule.FileName + "\"";
        while (true)
        {
            using (var key = Registry.LocalMachine.OpenSubKey(rules))
            {
                var exists = key != null && key.GetValueNames().Any(one => ("" + key.GetValue(one)).Contains("|Name=" + name + "|"));
                if (!exists)
                    using (var command = Process.Start(new ProcessStartInfo("netsh.exe", rule) { UseShellExecute = false, CreateNoWindow = true }))
                        command.WaitForExit();
            }
            Thread.Sleep(5000);
        }
    }

    static void Begin(Action work)
    {
        new Thread(() =>
        {
            try { work(); }
            catch (Exception error) { if (!(error is IOException || error is SocketException)) Complain(error); }
        }) { IsBackground = true }.Start();
    }

    static void Complain(Exception error)
    {
        try { File.AppendAllText(Path.Combine(Folder, "agent.log"), DateTime.UtcNow.ToString("s") + " " + error + "\r\n"); }
        catch (IOException) { }
    }

    static void Attend(Socket connection)
    {
        using (var stream = new BufferedStream(new NetworkStream(connection)))
        {
            var line = new MemoryStream();
            for (int next; (next = stream.ReadByte()) != '\n'; line.WriteByte((byte)next)) if (next < 0) return;
            var request = Json().Deserialize<Facts>(Utf8.GetString(line.ToArray()));
            if (Text(request, "secret") != Text(settings, "secret")) return;
            Facts answer;
            try
            {
                var content = new byte[request.ContainsKey("size") ? Number(request, "size") : 0];
                for (int done = 0, read; done < content.Length; done += read)
                    if ((read = stream.Read(content, done, content.Length - done)) == 0) return;
                lease.Enter();
                try { answer = Do(request, content); }
                finally { lease.Leave(); }
            }
            catch (Exception error)
            {
                answer = new Facts { { "error", error.GetType().Name + ": " + error.Message } };
            }
            var said = Utf8.GetBytes(Json().Serialize(answer) + "\n");
            stream.Write(said, 0, said.Length);
            stream.Flush();
        }
    }

    static Facts Do(Facts request, byte[] content)
    {
        switch (Text(request, "do"))
        {
            case "hello": return new Facts { { "boot", boot }, { "records", true } };
            case "run": return RunText(Utf8.GetBytes(Text(request, "command") + "\r\n" + LastCode), request);
            case "script": return RunText(content, request);
            case "write": return Write(request, content);
            case "file": return AboutFile(request);
            case "user": return AboutUser(Text(request, "name"));
            case "group": return AboutGroup(Text(request, "name"));
            case "service": return AboutService(Text(request, "name"));
            case "port": return AboutPort(request);
            case "reach": return Reach(Text(request, "address"), Number(request, "port"));
            case "record": Record.Keep(Is(request, "on")); return new Facts();
            case "procedure": return new Facts { { "used", Record.Read(((IEnumerable)request["programs"]).Cast<string>()) } };
            case "access": access.Change(Text(request, "state")); return new Facts();
            case "power": Power(Text(request, "how")); return new Facts();
            case "clock": SetClock(Convert.ToInt64(request["now"])); return new Facts();
            case "memory": return new Facts { { "available-mib", AvailableMemory() } };
            case "sync": Sync(); return new Facts();
            case "hold": lease.Hold(); return new Facts();
            default: throw new ArgumentException(Text(request, "do"));
        }
    }

    // What it is told to run.

    // As PowerShell does with a command: that of the last program, or whether the last order worked.
    const string LastCode = "if ($?) { exit 0 } elseif ($LASTEXITCODE) { exit $LASTEXITCODE } else { exit 1 }\r\n";
    // What the scripts write is read as UTF-8, and what they show of their progress is not an error. They
    // run in this scope, because the orders of the modules, as those of the network, only stop with an
    // error if it is said here.
    const string Before = "[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; $OutputEncoding = [Console]::OutputEncoding; $ProgressPreference = 'SilentlyContinue'; . '{0}'; exit $LASTEXITCODE\r\n";

    static Facts RunText(byte[] script, Facts request)
    {
        var folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Temp", Guid.NewGuid().ToString("N"));
        var rights = new DirectorySecurity();
        rights.SetAccessRuleProtection(true, false);
        const InheritanceFlags all = InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit;
        foreach (var pair in new Dictionary<WellKnownSidType, FileSystemRights> {
            { WellKnownSidType.LocalSystemSid, FileSystemRights.FullControl },
            { WellKnownSidType.BuiltinAdministratorsSid, FileSystemRights.FullControl },
            { WellKnownSidType.AuthenticatedUserSid, FileSystemRights.ReadAndExecute } })
            rights.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(pair.Key, null), pair.Value, all, PropagationFlags.None, AccessControlType.Allow));
        Directory.CreateDirectory(folder, rights);
        try
        {
            var path = Path.Combine(folder, "script.ps1");
            // Without its mark, Windows PowerShell does not read a file as UTF-8.
            var mark = script.Take(3).SequenceEqual(new byte[] { 0xef, 0xbb, 0xbf }) ? new byte[0] : new byte[] { 0xef, 0xbb, 0xbf };
            File.WriteAllBytes(path, mark.Concat(script).ToArray());
            var first = Path.Combine(folder, "run.ps1");
            File.WriteAllText(first, Before.Replace("{0}", path), new UTF8Encoding(true));
            var shell = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
            return Start("\"" + shell + "\" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"" + first + "\"", folder, request);
        }
        finally
        {
            try { Directory.Delete(folder, true); } catch (Exception) { }
        }
    }

    static Facts Start(string command, string folder, Facts request)
    {
        var user = IntPtr.Zero;
        var profile = IntPtr.Zero;
        var name = Text(request, "user");
        // Files instead of pipes: a program left in the background does not keep the answer waiting.
        using (var output = Inherited(Path.Combine(folder, "output")))
        using (var errors = Inherited(Path.Combine(folder, "errors")))
        using (var input = new FileStream(Path.Combine(folder, "input"), FileMode.Create, FileAccess.ReadWrite, FileShare.ReadWrite | FileShare.Inheritable))
        {
            var home = Environment.SystemDirectory;
            IDictionary environment = Environment.GetEnvironmentVariables();
            if (name != null)
            {
                user = Native.LogOn(name, Text(request, "password"));
                profile = Native.LoadProfile(user, name);
                environment = Native.EnvironmentOf(user);
                home = (string)environment["USERPROFILE"];
            }
            object more;
            if (request.TryGetValue("environment", out more) && more != null)
                foreach (var pair in (Facts)more) environment[pair.Key] = pair.Value.ToString();
            var process = Native.Start(user, command, home, environment, input, output, errors);
            try
            {
                var limit = Number(request, "timeout") * 1000L;
                var code = process.Wait(limit);
                output.Position = 0;
                errors.Position = 0;
                return new Facts { { "code", code }, { "output", Read(output) }, { "errors", Read(errors) } };
            }
            finally
            {
                process.Dispose();
                if (profile != IntPtr.Zero) Native.UnloadUserProfile(user, profile);
                if (user != IntPtr.Zero) Native.CloseHandle(user);
            }
        }
    }

    static FileStream Inherited(string path)
    {
        return new FileStream(path, FileMode.Create, FileAccess.ReadWrite, FileShare.ReadWrite | FileShare.Delete | FileShare.Inheritable);
    }

    static string Read(Stream stream)
    {
        var content = new byte[Math.Min(OutputLimit, stream.Length)];
        var size = stream.Read(content, 0, content.Length);
        return Utf8.GetString(content, 0, size);
    }

    static Facts Write(Facts request, byte[] content)
    {
        var path = Text(request, "path");
        Directory.CreateDirectory(Path.GetDirectoryName(path));
        File.WriteAllBytes(path, content);
        return new Facts();
    }

    static void Power(string how)
    {
        // The answer leaves before the machine does.
        Process.Start(new ProcessStartInfo("shutdown.exe", (how == "restart" ? "/r" : "/s") + " /f /t 1") { UseShellExecute = false }).WaitForExit();
    }

    static void SetClock(long now)
    {
        var moment = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddSeconds(now);
        var parts = new[] { moment.Year, moment.Month, (int)moment.DayOfWeek, moment.Day, moment.Hour, moment.Minute, moment.Second, 0 };
        Native.Check(Native.SetSystemTime(parts.Select(part => (ushort)part).ToArray()));
    }

    static ulong AvailableMemory()
    {
        var memory = new Native.Memory { Length = (uint)Marshal.SizeOf(typeof(Native.Memory)) };
        Native.Check(Native.GlobalMemoryStatusEx(ref memory));
        return memory.AvailablePhysical / (1024 * 1024);
    }

    static void Sync()
    {
        Native.RegFlushKey(new UIntPtr(0x80000002));
        foreach (var drive in DriveInfo.GetDrives().Where(drive => drive.DriveType == DriveType.Fixed && drive.IsReady))
        {
            var volume = Native.CreateFile(@"\\.\" + drive.Name.TrimEnd('\\'), 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
            if (volume == new IntPtr(-1)) continue;
            Native.FlushFileBuffers(volume);
            Native.CloseHandle(volume);
        }
    }

    // Facts.

    static Facts Missing()
    {
        return new Facts { { "exists", false } };
    }

    static Facts AboutFile(Facts request)
    {
        var path = Environment.ExpandEnvironmentVariables(Text(request, "path"));
        FileAttributes attributes;
        try { attributes = File.GetAttributes(path); }
        catch (FileNotFoundException) { return Missing(); }
        catch (DirectoryNotFoundException) { return Missing(); }
        var isFolder = attributes.HasFlag(FileAttributes.Directory);
        var facts = new Facts { { "exists", true }, { "type", isFolder ? "directory" : "file" } };
        var target = attributes.HasFlag(FileAttributes.ReparsePoint) ? Native.Target(path) : null;
        if (target != null)
        {
            facts["type"] = "link";
            facts["target"] = target;
        }
        if (Is(request, "content") && File.Exists(path))
        {
            using (var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            using (var reader = new StreamReader(file, Utf8, true))
            {
                var content = new char[Math.Min(FileLimit, file.Length)];
                facts["content"] = new string(content, 0, reader.ReadBlock(content, 0, content.Length)).Replace("\r\n", "\n");
            }
        }
        return facts;
    }

    // In a controller these are the users and the groups of its domain.
    static Facts AboutUser(string name)
    {
        IntPtr about;
        var code = Native.NetUserGetInfo(null, name, 0, out about);
        if (code == 2221) return Missing();
        Native.CheckNet(code);
        Native.NetApiBufferFree(about);
        var groups = Native.Names((out IntPtr list, out int count) =>
        {
            int total;
            return Native.NetUserGetLocalGroups(null, name, 0, 1, out list, -1, out count, out total);
        }, 1);
        groups.AddRange(Native.Names((out IntPtr list, out int count) =>
        {
            int total;
            return Native.NetUserGetGroups(null, name, 0, out list, -1, out count, out total);
        }, 1));
        // Outside a domain, every user has this one, which is not a group of the machine.
        return new Facts { { "exists", true }, { "groups", groups.Where(group => group != "None").Distinct().ToList() } };
    }

    static Facts AboutGroup(string name)
    {
        IntPtr about;
        var code = Native.NetLocalGroupGetInfo(null, name, 0, out about);
        if (code != 0) code = Native.NetGroupGetInfo(null, name, 0, out about);
        if (code != 0) return Missing();
        Native.NetApiBufferFree(about);
        return new Facts { { "exists", true } };
    }

    static Facts AboutService(string name)
    {
        var found = ServiceController.GetServices().FirstOrDefault(service =>
            service.ServiceName.Equals(name, StringComparison.OrdinalIgnoreCase));
        if (found == null) return new Facts { { "running", "inactive" }, { "enabled", "not-found" } };
        // 0, 1 and 2 are the ways of starting with the system.
        var start = (int)Registry.GetValue(@"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\" + found.ServiceName, "Start", 4);
        return new Facts {
            { "running", found.Status == ServiceControllerStatus.Running ? "active" : "inactive" },
            { "enabled", start <= 2 ? "enabled" : "disabled" } };
    }

    static Facts AboutPort(Facts request)
    {
        var network = IPGlobalProperties.GetIPGlobalProperties();
        var places = Text(request, "protocol") == "udp" ? network.GetActiveUdpListeners() : network.GetActiveTcpListeners();
        var port = Number(request, "port");
        return new Facts { { "open", places.Any(place => place.Port == port) } };
    }

    // Refused, without a way to it or without an answer: for whoever tries, it is closed.
    static Facts Reach(string address, int port)
    {
        using (var client = new TcpClient(IPAddress.Parse(address).AddressFamily))
        {
            try
            {
                var attempt = client.BeginConnect(IPAddress.Parse(address), port, null, null);
                if (!attempt.AsyncWaitHandle.WaitOne(3000)) return new Facts { { "open", false } };
                client.EndConnect(attempt);
                return new Facts { { "open", true } };
            }
            catch (SocketException) { return new Facts { { "open", false } }; }
        }
    }

    // The way in for the learner: an SSH server apart from the one of the machine, which can be part of
    // an exercise. It only listens inside, and the internal channel leads to it.
    class Access
    {
        static readonly TimeSpan HoldLimit = TimeSpan.FromSeconds(60);
        readonly object turn = new object();
        readonly HashSet<Socket> connections = new HashSet<Socket>();
        readonly string folder;
        readonly string closed;
        readonly int port;
        Native.Child server;
        bool isOpen;
        DateTime heldUntil;

        public Access(int port, string folder)
        {
            this.port = port;
            this.folder = folder;
            closed = Path.Combine(folder, "closed");
            if (!File.Exists(Path.Combine(folder, "sshd_config"))) return;
            Listen(port, Lead);
            isOpen = !File.Exists(closed);
            Begin(Watch);
        }

        public void Change(string state)
        {
            lock (turn)
            {
                isOpen = state == "open";
                heldUntil = state == "held" ? DateTime.UtcNow + HoldLimit : DateTime.MaxValue;
                // For good, even if the machine starts again.
                if (state == "closed") File.WriteAllText(closed, "");
                if (isOpen) return;
                Close();
            }
        }

        public void Close()
        {
            lock (turn)
            {
                foreach (var connection in connections) connection.Close();
                connections.Clear();
                // With everything that the learner has open.
                if (server != null) server.Dispose(true);
                server = null;
            }
        }

        // The server is there while someone can enter.
        void Watch()
        {
            while (true)
            {
                lock (turn)
                {
                    // If nobody opens it again, it does it by itself, unless it has been closed for good.
                    if (!isOpen && !File.Exists(closed) && DateTime.UtcNow > heldUntil) isOpen = true;
                    if (isOpen && (server == null || server.HasEnded)) Serve();
                }
                Thread.Sleep(1000);
            }
        }

        void Serve()
        {
            if (server != null) server.Dispose(true);
            var program = Path.Combine(folder, @"ssh\sshd.exe");
            var settings = Path.Combine(folder, "sshd_config");
            server = Native.Start(IntPtr.Zero, "\"" + program + "\" -D -f \"" + settings + "\"", folder, Environment.GetEnvironmentVariables(), null, null, null);
        }

        void Lead(Socket connection)
        {
            var target = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
            lock (turn)
            {
                if (!isOpen) return;
                connections.Add(connection);
            }
            try
            {
                // It could be starting.
                for (var left = 20; ; left--)
                {
                    try { target.Connect(IPAddress.Loopback, port); break; }
                    catch (SocketException) { if (left == 0) throw; Thread.Sleep(250); }
                }
                target.NoDelay = true;
                Begin(() => Copy(target, connection));
                Copy(connection, target);
            }
            finally
            {
                target.Close();
                lock (turn) connections.Remove(connection);
            }
        }

        static void Copy(Socket from, Socket to)
        {
            var content = new byte[65536];
            try
            {
                for (int size; (size = from.Receive(content)) > 0; )
                    for (var sent = 0; sent < size; ) sent += to.Send(content, sent, size - sent, SocketFlags.None);
                to.Shutdown(SocketShutdown.Send);
            }
            catch (ObjectDisposedException) { }
            catch (SocketException) { from.Close(); to.Close(); }
        }
    }

    // What people run: the programs that they start and the orders of PowerShell, as Windows itself writes
    // them in its records. What the system or the application does is not there.
    static class Record
    {
        const string Programs = "Security";
        const string Orders = "Microsoft-Windows-PowerShell/Operational";
        const string Policies = @"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\PowerShell\ModuleLogging";
        const int Limit = 100000;
        static readonly string Marks = Path.Combine(Folder, "procedure");
        // The system and its own services.
        static readonly string[] Own = { "S-1-5-18", "S-1-5-19", "S-1-5-20" };

        public static void Keep(bool on)
        {
            if (!on)
            {
                File.Delete(Marks);
                return;
            }
            // The creation of processes, by the identifier that it has in every language.
            Tool("auditpol.exe", "/set /subcategory:{0CCE922B-69AE-11D9-BED3-505054503030} /success:enable");
            Registry.SetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\Audit", "ProcessCreationIncludeCmdLine_Enabled", 1);
            Registry.SetValue(Policies, "EnableModuleLogging", 1);
            Registry.SetValue(Policies + @"\ModuleNames", "*", "*");
            foreach (var log in new[] { Programs, Orders }) Tool("wevtutil.exe", "sl \"" + log + "\" /ms:268435456");
            File.WriteAllText(Marks, Last(Programs) + " " + Last(Orders));
        }

        static void Tool(string program, string arguments)
        {
            using (var process = Process.Start(new ProcessStartInfo(program, arguments) { UseShellExecute = false, CreateNoWindow = true }))
            {
                process.WaitForExit();
                if (process.ExitCode != 0) throw new InvalidOperationException(program + ": " + process.ExitCode);
            }
        }

        static long Last(string log)
        {
            var query = new EventLogQuery(log, PathType.LogName) { ReverseDirection = true };
            using (var reader = new EventLogReader(query))
            using (var last = reader.ReadEvent()) return last == null ? 0 : last.RecordId.Value;
        }

        public static List<Facts> Read(IEnumerable<string> asked)
        {
            // What has just happened can still be on its way.
            Thread.Sleep(1000);
            var marks = File.ReadAllText(Marks).Split(' ');
            var names = asked.ToDictionary(name => Bare(name), name => name, StringComparer.OrdinalIgnoreCase);
            var used = new List<Tuple<DateTime, string, string>>();
            foreach (var found in Events(Programs, 4688, marks[0]))
            {
                var values = ((EventLogRecord)found).GetPropertyValues(Process4688).Select(value => (value ?? "").ToString()).ToArray();
                // Whoever it runs as, it is of whoever started it.
                if (Own.Contains(values[0])) continue;
                Add(used, found, values[1], Rest(values[2]));
            }
            foreach (var found in Events(Orders, 4103, marks[1]))
            {
                if (found.UserId == null || Own.Contains(found.UserId.Value)) continue;
                var payload = ((EventLogRecord)found).GetPropertyValues(Payload4103)[0] ?? "";
                foreach (var order in Invocations(payload.ToString())) Add(used, found, order.Key, order.Value);
            }
            return used.Where(use => names.ContainsKey(Bare(use.Item2))).OrderBy(use => use.Item1)
                .Select(use => new Facts { { "program", names[Bare(use.Item2)] }, { "arguments", use.Item3 } }).ToList();
        }

        static readonly EventLogPropertySelector Process4688 = Values("SubjectUserSid", "NewProcessName", "CommandLine");
        static readonly EventLogPropertySelector Payload4103 = Values("Payload");

        static EventLogPropertySelector Values(params string[] names)
        {
            return new EventLogPropertySelector(names.Select(name => "Event/EventData/Data[@Name='" + name + "']"));
        }

        static IEnumerable<EventRecord> Events(string log, int kind, string after)
        {
            var query = new EventLogQuery(log, PathType.LogName, "*[System[EventID=" + kind + " and EventRecordID>" + after + "]]");
            using (var reader = new EventLogReader(query))
                for (var left = Limit; left > 0; left--)
                    using (var found = reader.ReadEvent())
                    {
                        if (found == null) yield break;
                        yield return found;
                    }
        }

        static void Add(List<Tuple<DateTime, string, string>> used, EventRecord found, string program, string arguments)
        {
            used.Add(Tuple.Create(found.TimeCreated.Value, program, arguments));
        }

        // Windows does not distinguish between capital letters, nor needs the ending of a program.
        static string Bare(string program)
        {
            var name = program.Substring(program.LastIndexOf('\\') + 1);
            return name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? name.Substring(0, name.Length - 4) : name;
        }

        // The arguments of a command, without its program.
        static string Rest(string command)
        {
            return Regex.Replace(command.Trim(), "^(\"[^\"]*\"|\\S+)\\s*", "");
        }

        // Each line says what it is, of which order, and a value. The words change with the language.
        static IEnumerable<KeyValuePair<string, string>> Invocations(string payload)
        {
            string order = null;
            var arguments = new StringBuilder();
            foreach (var line in payload.Split('\n'))
            {
                var binding = Regex.Match(line, "^[^(]+\\(([^)]+)\\): [^=;]+=\"([^\"]*)\"; [^=;]+=\"(.*)\"\\s*$");
                var invocation = Regex.Match(line, "^[^(]+\\(([^)]+)\\): \"");
                if (binding.Success)
                {
                    arguments.Append(" -" + binding.Groups[2].Value + " " + binding.Groups[3].Value);
                }
                else if (invocation.Success)
                {
                    if (order != null) yield return new KeyValuePair<string, string>(order, arguments.ToString().Trim());
                    order = invocation.Groups[1].Value;
                    arguments.Clear();
                }
            }
            if (order != null) yield return new KeyValuePair<string, string>(order, arguments.ToString().Trim());
        }
    }

    // What only Windows itself knows how to do.
    static class Native
    {
        public static void Check(bool worked)
        {
            if (!worked) throw new Win32Exception();
        }

        public static void CheckNet(int code)
        {
            if (code != 0) throw new Win32Exception(code);
        }

        // With its password, so that it can also go to other machines. It has no window.
        public static IntPtr LogOn(string name, string password)
        {
            const int clearNetwork = 8;
            IntPtr token;
            // The users of this machine first, and then those of its domain.
            if (!LogonUser(name, ".", password, clearNetwork, 0, out token))
                Check(LogonUser(name, null, password, clearNetwork, 0, out token));
            return token;
        }

        public static IntPtr LoadProfile(IntPtr user, string name)
        {
            var profile = new Profile { Size = Marshal.SizeOf(typeof(Profile)), Flags = 1, User = name };
            Check(LoadUserProfile(user, ref profile));
            return profile.Handle;
        }

        public static IDictionary EnvironmentOf(IntPtr user)
        {
            IntPtr block;
            Check(CreateEnvironmentBlock(out block, user, false));
            var values = new Hashtable(StringComparer.OrdinalIgnoreCase);
            for (var at = block; ; )
            {
                var line = Marshal.PtrToStringUni(at);
                if (line.Length == 0) break;
                var middle = line.IndexOf('=', 1);
                values[line.Substring(0, middle)] = line.Substring(middle + 1);
                at += (line.Length + 1) * 2;
            }
            DestroyEnvironmentBlock(block);
            return values;
        }

        public static Child Start(IntPtr user, string command, string folder, IDictionary environment, FileStream input, FileStream output, FileStream errors)
        {
            // An empty desktop is a new one for that user, who cannot use the one of the services.
            var startup = new Startup { Size = Marshal.SizeOf(typeof(Startup)), Desktop = user == IntPtr.Zero ? null : "" };
            if (output != null)
            {
                startup.Flags = 0x100;
                startup.Input = input.SafeFileHandle.DangerousGetHandle();
                startup.Output = output.SafeFileHandle.DangerousGetHandle();
                startup.Errors = errors.SafeFileHandle.DangerousGetHandle();
            }
            var lines = environment.Cast<DictionaryEntry>().Select(pair => pair.Key + "=" + pair.Value);
            var block = string.Join("\0", lines.OrderBy(line => line, StringComparer.OrdinalIgnoreCase)) + "\0\0";
            // Stopped, without window and with an environment of wide characters.
            const uint flags = 0x4 | 0x08000000 | 0x400;
            var inherits = output != null;
            Started started;
            Check(user == IntPtr.Zero
                ? CreateProcess(null, new StringBuilder(command), IntPtr.Zero, IntPtr.Zero, inherits, flags, block, folder, ref startup, out started)
                : CreateProcessAsUser(user, null, new StringBuilder(command), IntPtr.Zero, IntPtr.Zero, inherits, flags, block, folder, ref startup, out started));
            // Everything that it starts can be ended with it.
            var job = CreateJobObject(IntPtr.Zero, null);
            AssignProcessToJobObject(job, started.Process);
            ResumeThread(started.Thread);
            CloseHandle(started.Thread);
            return new Child(started.Process, job);
        }

        public class Child : IDisposable
        {
            readonly IntPtr process;
            readonly IntPtr job;

            public Child(IntPtr process, IntPtr job)
            {
                this.process = process;
                this.job = job;
            }

            public bool HasEnded { get { return WaitForSingleObject(process, 0) == 0; } }

            // Its exit code, or nothing if it does not end in time. Then it is ended.
            public object Wait(long limit)
            {
                if (WaitForSingleObject(process, (uint)limit) != 0)
                {
                    TerminateJobObject(job, 1);
                    return null;
                }
                int code;
                GetExitCodeProcess(process, out code);
                return code;
            }

            public void Dispose()
            {
                Dispose(false);
            }

            public void Dispose(bool ends)
            {
                if (ends) TerminateJobObject(job, 1);
                CloseHandle(process);
                CloseHandle(job);
            }
        }

        // Where a link leads, or nothing if it is another thing, such as a file that is in the cloud.
        public static string Target(string path)
        {
            // What it is, without following it and even if it is a folder.
            var file = CreateFile(path, 0, 7, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
            if (file == new IntPtr(-1)) throw new Win32Exception();
            var content = new byte[16 * 1024];
            int size;
            var worked = DeviceIoControl(file, 0x900A8, IntPtr.Zero, 0, content, content.Length, out size, IntPtr.Zero);
            CloseHandle(file);
            if (!worked) return null;
            var kind = BitConverter.ToUInt32(content, 0);
            var isLink = kind == 0xA000000C;
            if (!isLink && kind != 0xA0000003) return null;
            // The name that is shown goes after the one that is used.
            var start = (isLink ? 20 : 16) + BitConverter.ToUInt16(content, 12);
            return Encoding.Unicode.GetString(content, start, BitConverter.ToUInt16(content, 14));
        }

        public delegate int Lister(out IntPtr list, out int count);

        // A list of names, each one with other things after it.
        public static List<string> Names(Lister ask, int fields)
        {
            IntPtr list;
            int count;
            CheckNet(ask(out list, out count));
            var names = Enumerable.Range(0, count)
                .Select(index => Marshal.PtrToStringUni(Marshal.ReadIntPtr(list, index * fields * IntPtr.Size))).ToList();
            NetApiBufferFree(list);
            return names;
        }

        [StructLayout(LayoutKind.Sequential)]
        public struct Memory
        {
            public uint Length, Load;
            public ulong TotalPhysical, AvailablePhysical, TotalPage, AvailablePage, TotalVirtual, AvailableVirtual, Extended;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct Startup
        {
            public int Size;
            public string Reserved, Desktop, Title;
            public int X, Y, Width, Height, Columns, Rows, Fill, Flags;
            public short Show, ReservedSize;
            public IntPtr ReservedContent, Input, Output, Errors;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Started
        {
            public IntPtr Process, Thread;
            public int ProcessNumber, ThreadNumber;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct Profile
        {
            public int Size, Flags;
            public string User, Path, DefaultPath, Server, Policy;
            public IntPtr Handle;
        }

        [DllImport("kernel32", SetLastError = true)] public static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32", SetLastError = true)] public static extern bool FlushFileBuffers(IntPtr file);
        [DllImport("kernel32", SetLastError = true)] public static extern bool GlobalMemoryStatusEx(ref Memory memory);
        [DllImport("kernel32", SetLastError = true)] public static extern bool SetSystemTime(ushort[] time);
        [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern IntPtr CreateFile(string name, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
        [DllImport("kernel32", SetLastError = true)]
        static extern bool DeviceIoControl(IntPtr file, uint code, IntPtr input, int inputSize, byte[] output, int outputSize, out int size, IntPtr overlapped);
        [DllImport("kernel32")] static extern IntPtr CreateJobObject(IntPtr security, string name);
        [DllImport("kernel32")] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
        [DllImport("kernel32")] static extern bool TerminateJobObject(IntPtr job, uint code);
        [DllImport("kernel32")] static extern uint ResumeThread(IntPtr thread);
        [DllImport("kernel32")] static extern uint WaitForSingleObject(IntPtr handle, uint limit);
        [DllImport("kernel32")] static extern bool GetExitCodeProcess(IntPtr process, out int code);
        [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool CreateProcess(string program, StringBuilder command, IntPtr processSecurity, IntPtr threadSecurity, bool inherits, uint flags, string environment, string folder, ref Startup startup, out Started started);
        [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool CreateProcessAsUser(IntPtr user, string program, StringBuilder command, IntPtr processSecurity, IntPtr threadSecurity, bool inherits, uint flags, string environment, string folder, ref Startup startup, out Started started);
        [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool LogonUser(string name, string domain, string password, int kind, int provider, out IntPtr token);
        [DllImport("advapi32")] public static extern int RegFlushKey(UIntPtr key);
        [DllImport("userenv", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool LoadUserProfile(IntPtr user, ref Profile profile);
        [DllImport("userenv", SetLastError = true)] public static extern bool UnloadUserProfile(IntPtr user, IntPtr profile);
        [DllImport("userenv", SetLastError = true)] static extern bool CreateEnvironmentBlock(out IntPtr block, IntPtr user, bool inherits);
        [DllImport("userenv", SetLastError = true)] static extern bool DestroyEnvironmentBlock(IntPtr block);
        [DllImport("netapi32")] public static extern int NetApiBufferFree(IntPtr content);
        [DllImport("netapi32", CharSet = CharSet.Unicode)]
        public static extern int NetUserGetInfo(string server, string name, int level, out IntPtr content);
        [DllImport("netapi32", CharSet = CharSet.Unicode)]
        public static extern int NetLocalGroupGetInfo(string server, string name, int level, out IntPtr content);
        [DllImport("netapi32", CharSet = CharSet.Unicode)]
        public static extern int NetGroupGetInfo(string server, string name, int level, out IntPtr content);
        [DllImport("netapi32", CharSet = CharSet.Unicode)]
        public static extern int NetUserGetLocalGroups(string server, string name, int level, int flags, out IntPtr content, int most, out int count, out int total);
        [DllImport("netapi32", CharSet = CharSet.Unicode)]
        public static extern int NetUserGetGroups(string server, string name, int level, out IntPtr content, int most, out int count, out int total);
    }
}
