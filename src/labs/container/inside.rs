//! What is asked to a container is done with the programs that any image has, called from outside. The
//! answers are the same as those of the program that the other machines have inside.

use std::time::{Duration, Instant};

use guest::{PASSWORD_CHECKERS, interpreter, is_open};
use serde_json::{Value, json};

use super::engine::{Engine, Said};
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};

const OUTPUT_LIMIT: usize = 1024 * 1024;
const FILE_LIMIT: usize = 8 * 1024 * 1024;
/// Extra time to answer, apart from what each order takes.
const PATIENCE: Duration = Duration::from_secs(20);

/// Command that says how much memory in MiB a container could do without. What the system keeps of
/// the files can be given up.
pub const UNUSED_MEMORY: &str = "\
cd /sys/fs/cgroup
if [ -f memory.max ]; then set -- memory.max memory.current inactive_file
else cd memory; set -- memory.limit_in_bytes memory.usage_in_bytes total_inactive_file; fi
while read -r name value; do [ \"$name\" = \"$3\" ] && files=$value; done < memory.stat
read -r limit < \"$1\"; read -r used < \"$2\"
echo $(((limit - used + ${files:-0}) / 1048576))";

/// Runs an action with its limit, away from the terminal, and says how it ended before what it wrote.
///
/// When its time ends, everything that hangs from it does too, also what has a group or a session of its
/// own, which `timeout` would leave. It is stopped first, because then it cannot start anything more.
/// `timeout` gives the action a group of its own, if it knows how to, so it can end it by itself.
///
/// What it writes goes to the memory only if the disk is full, because it could never end to write. The
/// action is told it too, because some shells write there what an order reads.
const RUN: &str = "\
limit=$1; size=$2; shift 2
free() { df -P -k \"$1\" | { while read -r name all used left rest; do free=$left; done; echo \"${free:-4096}\"; }; }
folder=$(mktemp -d) && (cd \"$folder\" && touch script output errors start) || full=yes
if [ -n \"$full\" ] || [ \"$(free \"$folder\")\" -lt 4096 ]; then
  other=$(mktemp -d -p /dev/shm) && { rm -rf \"$folder\"; folder=$other; export TMPDIR=/dev/shm; }
fi
[ -n \"$folder\" ] || exit 1
trap 'rm -rf \"$folder\"' EXIT
if [ \"$1\" = script ]; then shift; cat > \"$folder/script\"; set -- \"$@\" \"$folder/script\"; fi
cd ~ 2>/dev/null || cd /
{
  trap 'kill \"$!\"; wait \"$!\"; exit' TERM
  sleep \"$limit\" &
  wait \"$!\" || exit
  trap '' TERM
  read -r own rest < /proc/self/stat
  family=\" $$ \"; ended=; found=yes; rounds=0
  while [ -n \"$found\" ] && [ \"$rounds\" -lt 50 ]; do
    found=; rounds=$((rounds + 1))
    for process in /proc/[0-9]*/stat; do
      read -r about < \"$process\" || continue
      id=${about%% *}
      set -- ${about##*)}
      case $family in
        *\" $id \"*) ;;
        *\" $2 \"* | *\" $3 \"* | *\" $4 \"*)
          [ \"$id\" != \"$own\" ] || continue
          kill -STOP \"$id\"
          found=yes; ended=\"$ended $id\"; family=\"$family$id \" ;;
      esac
    done
  done
  kill -KILL $ended
} > /dev/null 2>&1 < /dev/null &
clock=$!
timeout -s KILL \"$((limit + 5))\" \"$@\" > \"$folder/output\" 2> \"$folder/errors\" < /dev/null
code=$?
kill \"$clock\"; wait \"$clock\"
head -c \"$size\" \"$folder/output\" > \"$folder/start\"
echo \"$code $(($(wc -c < \"$folder/start\")))\"
cat \"$folder/start\"
head -c \"$size\" \"$folder/errors\"";

/// A new owner takes away the special permissions, so they go at the end.
const WRITE: &str = "\
set -e
mkdir -p \"$(dirname \"$1\")\"
cat > \"$1\"
if [ -n \"$3\" ]; then chown \"$3:$(id -g \"$3\")\" \"$1\"; fi
if [ -n \"$2\" ]; then chmod \"$2\" \"$1\"; fi";

/// The state goes in a line, then where it goes if it is a link, and then its content.
const FILE: &str = "\
if [ -L \"$1\" ]; then kind=link
elif [ -d \"$1\" ]; then kind=directory
elif [ -f \"$1\" ]; then kind=file
elif [ -e \"$1\" ]; then kind=other
else echo missing; exit; fi
follow=-L; [ -e \"$1\" ] || follow=
echo \"$kind $(stat $follow -c '%a %u %g' \"$1\")\"
readlink \"$1\" || echo
if [ -n \"$2\" ] && [ -f \"$1\" ]; then head -c \"$2\" \"$1\"; fi";

/// Finds what can talk to a port in a small image, which does not usually have bash. Some versions of `nc`
/// go on when the other side ends, and that of busybox does not, so it goes first.
macro_rules! nc {
    () => {
        "if busybox --list 2> /dev/null | grep -qx nc; then nc='busybox nc'
else nc=$(command -v nc) || { echo 'the image has neither bash nor nc' >&2; exit 1; }; fi
"
    };
}

/// Refused, without a way to it or without an answer: for whoever tries, it is closed.
const REACH: &str = concat!(
    "\
if command -v bash > /dev/null; then
  timeout 3 bash -c 'exec 3<> \"/dev/tcp/$0/$1\"' \"$1\" \"$2\" 2> /dev/null && echo open || echo closed
  exit
fi
",
    nc!(),
    "$nc -z -w 3 \"$1\" \"$2\" 2> /dev/null && echo open || echo closed"
);

/// Whether what it reads is the password of an account, or `unknown` if the image has nothing that knows
/// how to compare it: neither what every Linux with PAM has, nor Perl, nor BusyBox. The password is never
/// an argument of a program, which whoever is inside can see.
const PASSWORD: &str = "\
account=$1; shift
password=$(cat)
for checker; do
  [ -x \"$checker\" ] || continue
  printf '%s\\0' \"$password\" | \"$checker\" \"$account\" nonull > /dev/null 2>&1 && echo yes || echo no
  exit
done
while IFS=: read -r name kept rest; do [ \"$name\" != \"$account\" ] || break; done < /etc/shadow
case $kept in '' | '!'* | '*'*) echo no; exit ;; esac
if command -v perl > /dev/null; then
  printf '%s\\n%s' \"$kept\" \"$password\" |
    perl -e 'chomp($kept = <STDIN>); $/ = undef; exit(crypt(<STDIN>, $kept) ne $kept)' && echo yes || echo no
  exit
fi
kind=${kept#?}; kind=${kind%%\\$*}
salt=${kept#\\$*\\$}; salt=${salt%\\$*}
case $kind in 1) kind=md5 ;; 5) kind=sha256 ;; 6) kind=sha512 ;; *) kind= ;; esac
if [ -n \"$kind\" ] && command -v cryptpw > /dev/null; then
  made=$(printf '%s\\n' \"$password\" | cryptpw -m \"$kind\" -S \"$salt\")
  if [ \"${made%\\$*}\" = \"${kept%\\$*}\" ]; then
    [ \"$made\" = \"$kept\" ] && echo yes || echo no
    exit
  fi
fi
echo unknown";

/// Joins whoever enters with a port. When one of them ends, the other has nothing to wait for. Without a
/// port, it only says whether it could.
pub const JOIN: &str = concat!(
    "\
if command -v bash > /dev/null; then
  [ -n \"$1\" ] || exit 0
  exec bash -c '
exec 3<> \"/dev/tcp/127.0.0.1/$0\" || exit 1
{ cat <&3; kill $$; } &
cat >&3
kill $!' \"$1\"
fi
",
    nc!(),
    "[ -z \"$1\" ] || exec $nc 127.0.0.1 \"$1\""
);

/// Fails if nothing in the image can take the learner to a port.
pub fn refuse_without_ports(engine: Engine, machine: &str) -> Result<()> {
    let found = exec(engine, machine, &[], &[JOIN], &[], PATIENCE);
    found.map(drop).map_err(|error| match error.code {
        Code::StepFailed => Error::new(Code::NoPages, error.detail),
        _ => error,
    })
}

fn folder() -> String {
    let name = BRAND["identifier"].as_str().unwrap_or_default();
    format!("/usr/local/lib/{name}")
}

/// What the learner runs to enter.
pub fn entrance() -> String {
    format!("sh {}/enter", folder())
}

/// Command that prepares the user of the learner and the way in. An image does not usually have
/// `sudo`: then the one who enters is already the administrator, and `sudo` only runs what follows.
pub fn welcome(learner: &str, is_admin: bool) -> String {
    let folder = folder();
    let as_learner = format!("exec su -l {learner}");
    let as_root = format!(
        "export HOME=~{learner}\n\
         cd ~\n\
         if command -v bash > /dev/null; then exec bash -l; else exec sh -l; fi"
    );
    let sudo = "#!/bin/sh\n\
                # There is no sudo in this image. Whoever uses this is already the administrator.\n\
                if [ \"$1\" = -u ]; then\n\
                \x20 user=$2; shift 2\n\
                \x20 exec su -s /bin/sh \"$user\" -c '\"$0\" \"$@\"' -- \"$@\"\n\
                fi\n\
                case $1 in\n\
                \x20 -i | -s) exec sh -l ;;\n\
                \x20 -n | -E | --) shift ;;\n\
                esac\n\
                exec \"$@\"";
    let admin = match is_admin {
        false => format!("enter='{as_learner}'"),
        true => format!(
            "if command -v sudo > /dev/null; then\n\
             \x20 mkdir -p /etc/sudoers.d\n\
             \x20 echo '{learner} ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/{learner}\n\
             \x20 chmod 440 /etc/sudoers.d/{learner}\n\
             \x20 enter='{as_learner}'\n\
             else\n\
             \x20 mkdir -p /usr/local/bin\n\
             \x20 cat > /usr/local/bin/sudo <<'END'\n{sudo}\nEND\n\
             \x20 chmod 755 /usr/local/bin/sudo\n\
             \x20 enter='{as_root}'\n\
             fi"
        ),
    };
    format!(
        "set -e\n\
         if ! id {learner} > /dev/null 2>&1; then\n\
         \x20 shell=/bin/sh; [ ! -x /bin/bash ] || shell=/bin/bash\n\
         \x20 if command -v useradd > /dev/null; then useradd -m -s $shell {learner}\n\
         \x20 else adduser -D -s $shell {learner}; fi\n\
         fi\n\
         {admin}\n\
         mkdir -p {folder}\n\
         echo \"$enter\" > {folder}/enter"
    )
}

/// MiB of memory that a container takes.
pub fn used_memory(engine: Engine, machine: &str) -> Result<u64> {
    let files = "/sys/fs/cgroup/memory.current /sys/fs/cgroup/memory/memory.usage_in_bytes";
    let question = format!("cat {files} 2> /dev/null || true");
    let said = exec(engine, machine, &[], &[&question], &[], PATIENCE)?;
    let used = text(&said.output).trim().parse::<u64>();
    let used = used.map_err(|error| Error::new(Code::NoAnswer, error))?;
    Ok(used / (1024 * 1024))
}

fn text(content: &[u8]) -> String {
    String::from_utf8_lossy(content).into_owned()
}

/// Runs a script of `sh` in a container, with its arguments and something to read.
fn exec(
    engine: Engine,
    machine: &str,
    options: &[String],
    script: &[&str],
    input: &[u8],
    limit: Duration,
) -> Result<Said> {
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    let (script, arguments) = script.split_first().expect("there is a script");
    let start = [&["exec", "--interactive"], &options[..]].concat();
    let order = [&start[..], &[machine, "sh", "-c", script, "sh"], arguments].concat();
    let said = engine.run(&order, input, limit)?;
    match said.code {
        Some(0) => Ok(said),
        None => Err(Error::new(Code::NoAnswer, "no answer")),
        Some(_) => {
            let question = ["inspect", "--format", "{{.State.Running}}", machine];
            let is_on = engine.ask(&question).is_ok_and(|on| on.trim() == "true");
            let code = if is_on {
                Code::StepFailed
            } else {
                Code::NoAnswer
            };
            Err(Error::new(code, said.errors))
        }
    }
}

pub fn answer(engine: Engine, machine: &str, request: &Value, content: &[u8]) -> Result<Value> {
    let ask = |script: &[&str], input: &[u8]| exec(engine, machine, &[], script, input, PATIENCE);
    let asked = |name: &str| request[name].as_str().unwrap_or_default();
    match asked("do") {
        "hello" => {
            // Each start has its own moment.
            let format = "{{.State.Running}} {{.State.StartedAt}}";
            let said = engine.ask(&["inspect", "--format", format, machine])?;
            match said.trim().split_once(' ') {
                Some(("true", moment)) => Ok(json!({ "boot": moment })),
                _ => Err(Error::new(Code::NoAnswer, said.trim())),
            }
        }
        kind @ ("run" | "script") => {
            let seconds = request["timeout"].as_u64().unwrap_or(60);
            let mut options = vec!["--env=LANG=C.UTF-8".to_string()];
            if let Some(user) = request["user"].as_str() {
                options.extend([
                    format!("--user={user}"),
                    format!("--env=USER={user}"),
                    format!("--env=LOGNAME={user}"),
                ]);
            }
            for (name, value) in request["environment"].as_object().into_iter().flatten() {
                let value = value.as_str().unwrap_or_default();
                options.push(format!("--env={name}={value}"));
            }
            let (limit, size) = (seconds.to_string(), OUTPUT_LIMIT.to_string());
            let mut script = vec![RUN, &limit, &size];
            let interpreter = interpreter(content);
            if kind == "script" {
                script.push("script");
                script.extend(interpreter.iter().map(String::as_str));
            } else {
                script.extend(["/bin/sh", "-c", asked("command")]);
            }
            let start = Instant::now();
            let time = Duration::from_secs(seconds);
            let said = exec(engine, machine, &options, &script, content, time + PATIENCE)?;
            let is_late = start.elapsed() >= time;
            outcome(&said.output, is_late)
                .ok_or_else(|| Error::new(Code::StepFailed, "it has written something else"))
        }
        "write" => {
            let script = [WRITE, asked("path"), asked("mode"), asked("owner")];
            ask(&script, content).map(|_| json!({}))
        }
        "file" => {
            let size = match request["content"] == true {
                true => FILE_LIMIT.to_string(),
                false => String::new(),
            };
            let said = ask(&[FILE, asked("path"), &size], &[])?;
            let accounts = Accounts::read(engine, machine)?;
            file(&said.output, &accounts, !size.is_empty())
                .ok_or_else(|| Error::new(Code::StepFailed, asked("path")))
        }
        "user" => {
            let mut user = Accounts::read(engine, machine)?.user(asked("name"));
            let password = asked("password");
            if user["exists"] == true && !password.is_empty() {
                let script = [&[PASSWORD, asked("name")], &PASSWORD_CHECKERS[..]].concat();
                let said = ask(&script, password.as_bytes())?;
                user["password"] = match text(&said.output).trim() {
                    "unknown" => Value::Null,
                    said => json!(said == "yes"),
                };
            }
            Ok(user)
        }
        "group" => {
            let accounts = Accounts::read(engine, machine)?;
            let group = accounts.groups.iter().find(|one| one[0] == asked("name"));
            Ok(match group.and_then(|group| group.get(2)) {
                Some(number) => json!({ "exists": true, "gid": number.parse::<u64>().ok() }),
                None => json!({ "exists": false }),
            })
        }
        "port" => {
            let protocol = asked("protocol");
            let question = format!("cat /proc/net/{protocol} /proc/net/{protocol}6 2> /dev/null");
            let said = ask(&[&format!("{question} || true")], &[])?;
            let port = request["port"].as_u64().unwrap_or(0);
            Ok(json!({ "open": is_open(&text(&said.output), protocol, port) }))
        }
        "reach" => {
            let port = request["port"].to_string();
            let said = ask(&[REACH, asked("address"), &port], &[])?;
            Ok(json!({ "open": text(&said.output).trim() == "open" }))
        }
        other => Err(Error::new(
            Code::StepFailed,
            format!("a container cannot answer {other}"),
        )),
    }
}

/// What a command did, from what `RUN` writes.
fn outcome(said: &[u8], is_late: bool) -> Option<Value> {
    let end = said.iter().position(|byte| *byte == b'\n')?;
    let line = text(&said[..end]);
    let (code, size) = line.split_once(' ')?;
    let (code, size): (i64, usize) = (code.parse().ok()?, size.parse().ok()?);
    let (output, errors) = said[end + 1..].split_at_checked(size)?;
    // It was killed because of the time, and not by itself.
    let code = (code != 137 || !is_late).then_some(code);
    Some(json!({ "code": code, "output": text(output), "errors": text(errors) }))
}

fn file(said: &[u8], accounts: &Accounts, reads: bool) -> Option<Value> {
    let mut parts = said.splitn(3, |byte| *byte == b'\n');
    let state = text(parts.next()?);
    if state == "missing" {
        return Some(json!({ "exists": false }));
    }
    let words: Vec<&str> = state.split(' ').collect();
    let [kind, mode, user, group] = words[..] else {
        return None;
    };
    let mut facts = json!({
        "exists": true,
        "type": kind,
        "mode": mode,
        "owner": Accounts::name(&accounts.users, user),
        "group": Accounts::name(&accounts.groups, group),
    });
    let target = text(parts.next()?);
    if kind == "link" {
        facts["target"] = json!(target);
    }
    if reads {
        facts["content"] = json!(text(parts.next().unwrap_or_default()));
    }
    Some(facts)
}

/// The users and the groups of a container, each one with its parts.
struct Accounts {
    users: Vec<Vec<String>>,
    groups: Vec<Vec<String>>,
}

impl Accounts {
    fn read(engine: Engine, machine: &str) -> Result<Self> {
        let question = "cat /etc/passwd; echo; cat /etc/group";
        let said = exec(engine, machine, &[], &[question], &[], PATIENCE)?;
        Ok(Accounts::parse(&text(&said.output)))
    }

    /// An empty line goes between both.
    fn parse(said: &str) -> Self {
        let (users, groups) = said.split_once("\n\n").unwrap_or((said, ""));
        let parts = |lines: &str| {
            let lines = lines.lines().filter(|line| line.contains(':'));
            lines
                .map(|line| line.split(':').map(str::to_string).collect())
                .collect()
        };
        Accounts {
            users: parts(users),
            groups: parts(groups),
        }
    }

    fn name(accounts: &[Vec<String>], number: &str) -> String {
        let mut accounts = accounts.iter();
        let found = accounts.find(|parts| parts.get(2).is_some_and(|own| own == number));
        found.map_or(number, |parts| &parts[0]).to_string()
    }

    fn user(&self, name: &str) -> Value {
        let found = self.users.iter().find(|parts| parts[0] == name);
        let Some([_, _, number, group, _, home, shell, ..]) = found.map(Vec::as_slice) else {
            return json!({ "exists": false });
        };
        let main = Accounts::name(&self.groups, group);
        let has = |parts: &&Vec<String>| {
            let mut members = parts.get(3).into_iter().flat_map(|all| all.split(','));
            members.any(|member| member == name) && parts[0] != main
        };
        let others = self.groups.iter().filter(has).map(|parts| parts[0].clone());
        let groups: Vec<String> = [main.clone()].into_iter().chain(others).collect();
        json!({
            "exists": true,
            "uid": number.parse::<u64>().ok(),
            "group": main,
            "groups": groups,
            "home": home,
            "shell": shell,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNTS: &str = "root:x:0:0:root:/root:/bin/bash\nana:x:1001:1001::/home/ana:/bin/sh\n\n\
                            root:x:0:\nana:x:1001:\ncrew:x:2000:luis,ana\nother:x:2001:anabel\n";

    #[test]
    fn the_accounts_are_read_as_the_system_does() {
        let accounts = Accounts::parse(ACCOUNTS);
        assert_eq!(
            accounts.user("ana"),
            json!({
                "exists": true, "uid": 1001, "group": "ana", "groups": ["ana", "crew"],
                "home": "/home/ana", "shell": "/bin/sh",
            })
        );
        assert_eq!(accounts.user("luis"), json!({ "exists": false }));
        assert_eq!(Accounts::name(&accounts.users, "1001"), "ana");
        assert_eq!(Accounts::name(&accounts.users, "77"), "77");
    }

    #[cfg(unix)]
    #[test]
    fn a_port_is_reached_with_what_the_image_has() {
        let run = |image: &str, script: &str, arguments: &[&str]| {
            let script = format!(
                "PATH=\ngrep() {{ while read -r line; do [ \"$line\" != nc ] || return 0; done; return 1; }}\n\
                 {image}\n{script}"
            );
            let mut command = std::process::Command::new("/bin/sh");
            let said = command.args(["-c", &script, "sh"]).args(arguments);
            let said = said.output().unwrap();
            (said.status.success(), text(&said.stdout).trim().to_string())
        };
        let nothing = "";
        let small = "busybox() { [ \"$1\" != --list ] || { echo ls; echo nc; }; }";
        let other = "nc() { false; }";
        for (image, can, answer) in [
            (nothing, false, ""),
            (small, true, "open"),
            (other, true, "closed"),
        ] {
            assert_eq!(run(image, JOIN, &[]).0, can, "{image}");
            let reached = run(image, REACH, &["10.0.0.1", "80"]);
            assert_eq!(reached, (can, answer.to_string()), "{image}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_action_has_where_to_write_and_nothing_of_it_outlives_its_time() {
        let run = |disk: &str, limit: &str, action: &str| {
            let mut command = std::process::Command::new("/bin/sh");
            command.args(["-c", &format!("{disk}\n{RUN}"), "sh", limit, "100"]);
            let said = command.args(["/bin/sh", "-c", action]).output().unwrap();
            outcome(&said.stdout, false).unwrap()
        };
        assert_eq!(
            run("", "60", "echo one; echo two >&2; exit 3"),
            json!({ "code": 3, "output": "one\n", "errors": "two\n" })
        );
        // What it writes only goes to the memory with a full disk.
        let full = "df() { echo 'overlay 100 98 2 98% /'; }";
        let is_in_memory = |disk: &str| {
            let place = run(
                disk,
                "60",
                "readlink /proc/self/fd/1; echo \"${TMPDIR:-none}\"",
            );
            let place = place["output"].as_str().unwrap();
            let is_told = place.ends_with("\n/dev/shm\n");
            assert_eq!(place.starts_with("/dev/shm/"), is_told, "{place}");
            is_told
        };
        assert!(is_in_memory(full) && !is_in_memory(""));
        // It is as if it had been killed by someone else, because nobody looks at the time here.
        let late = run(
            "",
            "1",
            "echo half; setsid sleep 98764 & timeout 98765 sleep 98766",
        );
        assert_eq!(
            (&late["code"], &late["output"]),
            (&json!(137), &json!("half\n"))
        );
        let lives = || {
            let all = std::fs::read_dir("/proc").unwrap().flatten();
            let orders = all.filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok());
            let mut orders = orders.filter(|order| order.starts_with(b"sleep\09876"));
            orders.next().is_some()
        };
        // They take a moment to go away.
        let start = Instant::now();
        while lives() && start.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!lives());
    }

    #[test]
    fn a_file_is_described() {
        let accounts = Accounts::parse(ACCOUNTS);
        let read = |said: &str, reads| file(said.as_bytes(), &accounts, reads).unwrap();
        assert_eq!(read("missing\n", true), json!({ "exists": false }));
        assert_eq!(
            read("file 640 0 2000\n\none\n\ntwo\n", true),
            json!({
                "exists": true, "type": "file", "mode": "640", "owner": "root", "group": "crew",
                "content": "one\n\ntwo\n",
            })
        );
        let link = read("link 777 1001 1001\n/etc/a b\n", false);
        assert_eq!(link["target"], "/etc/a b");
        assert_eq!(link.get("content"), None);
        assert!(file(b"file \n\n", &accounts, false).is_none());
    }

    #[test]
    fn the_output_of_a_command_is_separated_from_its_errors() {
        let read = |said: &str, late| outcome(said.as_bytes(), late).unwrap();
        assert_eq!(
            read("3 4\none\ntwo", false),
            json!({ "code": 3, "output": "one\n", "errors": "two" })
        );
        assert_eq!(read("137 0\n", true)["code"], Value::Null);
        assert_eq!(read("137 0\n", false)["code"], 137);
        assert!(outcome(b"0 9\none", false).is_none());
    }
}
