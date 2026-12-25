#!/usr/bin/env python3
"""Tries install.sh without installing anything: sudo, the package managers, curl and Docker are
stand-ins that only write down what they were asked. A made-up terminal presses Ctrl-C.

  python3 tools/install_test.py [-k part of a test's name]
"""

import os
import pty
import re
import select
import shutil
import signal
import subprocess
import tarfile
import tempfile
import time
import unittest
from hashlib import sha256
from pathlib import Path

SCRIPT = Path(os.environ.get("INSTALL_SH", Path(__file__).parent.parent / "install.sh"))

# Like the real sudo, it goes on after Ctrl-C when the program it started does.
SUDO = r"""#!/bin/bash
case "$*" in -v | "-n true") exit 0 ;; esac
while [ "$1" = env ] || [[ "$1" == *=* ]]; do shift; done
trap '' INT
echo "$*" >>"$FAKE/calls"
if [ -n "$SLOW" ] && [[ "$*" =~ $SLOW ]]; then sleep 1.5; fi
case "$*" in
    "apt-get update") cat "$FAKE/update"; exit "$(cat "$FAKE/update-code")" ;;
    "docker compose version") [ -e "$FAKE/compose" ] ;;
    "systemctl enable --now docker") [ ! -e "$FAKE/no-service" ] ;;
    *docker-compose*" up "*) exit 0 ;;
    apt-get* | pacman*)
        if [ -e "$FAKE/missing" ] && [[ "$*" =~ $(cat "$FAKE/missing") ]]; then echo "E: Unable to locate package"; exit 100; fi
        [[ "$*" != *docker-compose-v2* ]] || touch "$FAKE/compose" ;;
    install* | rm*) exec "$@" ;;
esac
"""
CURL = r"""#!/bin/bash
out=""
while [ $# -gt 0 ]; do
    case "$1" in -o) out="$2"; shift ;; --max-time) limit="$2"; shift ;; http*) url="$1" ;; esac
    shift
done
echo "curl $url" >>"$FAKE/calls"
# A slow connection: the app would take ten minutes.
if [ -e "$FAKE/slow-line" ] && [[ "$url" = *.tar.gz ]] && [ "${limit:-600}" -lt 600 ]; then exit 28; fi
if [ -n "$SLOW" ] && [[ "curl $url" =~ $SLOW ]]; then sleep 5; fi
case "$url" in
    */api/v1/stats) ;;
    */refs/heads/*) cat "$FAKE/source.tar.gz" ;;
    *) cp "$FAKE/${url##*/}" "$out" ;;
esac
"""
CARGO = r"""#!/bin/bash
echo "cargo $1" >>"$FAKE/calls"
if [ -n "$SLOW" ] && [[ "cargo $1" =~ $SLOW ]]; then sleep 5; fi
while [ $# -gt 1 ]; do
    if [ "$1" = --target-dir ]; then mkdir -p "$2/release"; cp "$FAKE/bin/app" "$2/release/hometube"; fi
    shift
done
"""
APP = '#!/bin/bash\n[ "$1" != --server-files ] || echo "$FAKE"\n'
# The terminal stays open afterwards, as it does for a person.
PROMPT = """trap : INT
cat install.sh | bash -s -- "$@"
echo "ENDED ${PIPESTATUS[1]}."
exec sleep 60"""
GONE = "http://example.org/old gone Release"


class Install(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="hometube install "))
        self.addCleanup(shutil.rmtree, self.dir, True)
        d, tools = self.dir, self.dir / "bin"
        tools.mkdir()
        for name, text in {
            "sudo": SUDO,
            "curl": CURL,
            "cargo": CARGO,
            "app": APP,
            "rustc": "#!/bin/bash\necho rustc 1.99.0\n",
            "id": '#!/bin/bash\ncase "$1" in -u) echo 1000 ;; -un) echo kim ;; *) echo kim ;; esac\n',
        }.items():
            (tools / name).write_text(text)
            (tools / name).chmod(0o755)
        for name in ("docker", "systemctl", "ffmpeg", "update-desktop-database"):
            (tools / name).symlink_to("/bin/true")
        (d / "hometube.svg").write_text("<svg/>")
        ready = d / "hometube-linux-x86_64.tar.gz"
        with tarfile.open(ready, "w:gz") as t:
            t.add(tools / "app", "hometube")
            t.add(d / "hometube.svg", "hometube.svg")
        (d / (ready.name + ".sha256")).write_text(
            f"{sha256(ready.read_bytes()).hexdigest()}  {ready.name}\n"
        )
        with tarfile.open(d / "source.tar.gz", "w:gz") as t:
            t.add(d / "hometube.svg", "hometube-main/assets/hometube.svg")
        (d / "calls").touch()
        (d / "update").write_text("")
        (d / "update-code").write_text("0")
        (d / "os-release").write_text("ID=debian\n")
        text = SCRIPT.read_text().replace("/etc/os-release", '"$FAKE/os-release"')
        text = text.replace("/usr/lib/modules", '"$FAKE/modules"').replace("/usr/local", f"{d}/usr")
        (d / "install.sh").write_text(text)

    def start(self, *options, slow="", path=None):
        """Runs the script the way the README says, piped into bash, at a terminal."""
        env = {
            "PATH": path or f"{self.dir}/bin:/usr/bin:/bin",
            "HOME": str(self.dir / "home"),
            "LANG": "C.UTF-8",
            "TERM": "xterm",
            "FAKE": str(self.dir),
            "SLOW": slow,
            # Of another project of the person.
            "COMPOSE_PROJECT_NAME": "theirs",
        }
        pid, self.tty = pty.fork()
        if pid == 0:
            os.chdir(self.dir)
            os.execve(
                "/bin/bash",
                ["bash", "-c", PROMPT, "-", *options],
                env,
            )
        self.screen = ""
        self.addCleanup(self.close, pid, self.tty)

    def close(self, pid, tty):
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        os.close(tty)

    def read(self, secs):
        if select.select([self.tty], [], [], secs)[0]:
            self.screen += os.read(self.tty, 65536).decode(errors="replace")

    def end(self, secs=30):
        """Waits for the prompt to come back; the exit code."""
        limit = time.time() + secs
        while time.time() < limit:
            self.read(0.05)
            if m := re.search(r"ENDED (\d+)\.", self.screen):
                self.screen = re.sub(r"\x1b\[[0-9;]*[mK]", "", self.screen)
                return int(m[1])
        self.fail(f"The script didn't end:\n{self.screen}")

    def calls(self):
        return (self.dir / "calls").read_text().splitlines()

    def left(self):
        return [p.name for p in (self.dir / "home/.cache").glob("hometube-install.*") if p.is_dir()]

    def stop_at(self, what, *options, done=()):
        """Ctrl-C while `what` runs: nothing may start after it, and the person hears what was done."""
        self.start(*options, slow=what)
        limit = time.time() + 20
        while not any(re.search(what, c) for c in self.calls()):
            self.read(0.02)
            self.assertLess(time.time(), limit, f"never got to {what}:\n{self.screen}")
        time.sleep(0.2)
        before = self.calls()
        os.write(self.tty, b"\x03")
        code = self.end()
        time.sleep(2)
        self.assertEqual(self.calls(), before, "started after Ctrl-C")
        self.assertEqual(code, 130, self.screen)
        self.assertIn("Stopped", self.screen)
        said = self.screen.split("Stopped")[1]
        for step in done:
            self.assertIn(step, said.split("Not finished")[0])
        self.assertEqual(self.left(), [], "a folder was left behind")
        return said

    def both(self, what, *options, done=()):
        for how in ([], ["--verbose"]):
            with self.subTest(how=how):
                (self.dir / "calls").write_text("")
                (self.dir / "compose").unlink(missing_ok=True)
                self.stop_at(what, *options, *how, done=done)

    def test_ctrl_c_while_looking_for_packages(self):
        self.both("apt-get update")

    def test_ctrl_c_while_installing_packages(self):
        self.both("apt-get install -y curl")

    def test_ctrl_c_while_installing_packages_on_arch(self):
        (self.dir / "os-release").write_text("ID=arch\n")
        self.both("pacman -S .* mpv")

    def test_ctrl_c_while_downloading(self):
        self.both("curl .*x86_64.tar.gz$", done=["Installing runtime packages"])

    def test_ctrl_c_while_installing_build_tools(self):
        self.both("build-essential", "--build", done=["Installing runtime packages"])

    def test_ctrl_c_while_building(self):
        self.both("cargo build", "--build", done=["Downloading HomeTube source"])

    def test_ctrl_c_while_copying_the_app(self):
        self.both("install .*hometube.svg", done=["Downloading ready-made HomeTube"])

    def test_ctrl_c_while_setting_up_docker(self):
        self.both("install -y docker-compose-plugin", "--server", done=["Installing HomeTube"])

    def test_ctrl_c_while_joining_the_group(self):
        self.both("groupadd", "--server", done=["Installing HomeTube"])

    def test_ctrl_c_while_being_added_to_the_group_still_says_so(self):
        for how in ([], ["--verbose"]):
            with self.subTest(how=how):
                (self.dir / "calls").write_text("")
                (self.dir / "compose").unlink(missing_ok=True)
                self.assertIn("added to the 'docker' group", self.stop_at("usermod", "--server", *how))

    def test_ctrl_c_while_starting_the_server(self):
        self.both("docker compose .* up ", "--server", done=["Setting up Docker"])

    def test_ctrl_c_while_uninstalling(self):
        file = self.dir / "home/.local/share/hometube/invidious/docker-compose.yml"
        file.parent.mkdir(parents=True)
        file.touch()
        self.both("docker compose .* down", "--uninstall")

    def test_ctrl_c_is_answered_right_away(self):
        self.start(slow="apt-get install -y curl")
        while not any("install -y curl" in c for c in self.calls()):
            self.read(0.02)
        os.write(self.tty, b"\x03")
        limit = time.time() + 0.8
        while time.time() < limit and "Stopping" not in self.screen:
            self.read(0.02)
        self.assertIn("Stopping", self.screen)
        self.end()

    def test_without_ctrl_c_everything_is_installed(self):
        for how in ([], ["--verbose"], ["--build"]):
            with self.subTest(how=how):
                (self.dir / "calls").write_text("")
                (self.dir / "compose").unlink(missing_ok=True)
                self.start("--server", *how)
                self.assertEqual(self.end(), 0, self.screen)
                self.assertIn("Done. Open HomeTube", self.screen)
                self.assertIn("usermod -aG docker kim", self.calls())
                self.assertTrue((self.dir / "usr/bin/hometube").exists())
                self.assertEqual(self.left(), [])

    def test_a_server_is_only_set_up_for_those_who_want_one(self):
        docker = lambda: [c for c in self.calls() if re.search("docker|usermod", c)]
        self.start()
        self.assertEqual(self.end(), 0, self.screen)
        self.assertIn("Done. Open HomeTube", self.screen)
        self.assertEqual(docker(), [])
        # Somebody who has one from before gets the newest of that too, unless they say no.
        file = self.dir / "home/.local/share/hometube/invidious/docker-compose.yml"
        file.parent.mkdir(parents=True)
        file.touch()
        self.start("--no-server")
        self.assertEqual(self.end(), 0, self.screen)
        self.assertEqual(docker(), [])
        self.start()
        self.assertEqual(self.end(), 0, self.screen)
        self.assertTrue([c for c in docker() if " up " in c], self.calls())

    def test_a_slow_connection_still_gets_the_ready_made_app(self):
        (self.dir / "slow-line").touch()
        self.start("--no-server")
        self.assertEqual(self.end(), 0, self.screen)
        self.assertFalse([c for c in self.calls() if c.startswith("cargo")], "it was built instead")

    def test_after_a_new_kernel_it_says_to_restart(self):
        (self.dir / "no-service").touch()
        (self.dir / "modules/9.9.9-newer").mkdir(parents=True)
        self.start("--server")
        self.assertEqual(self.end(), 0, self.screen)
        self.assertIn("Restart the computer", self.screen)
        self.assertNotIn("Starting Invidious server", self.screen)
        self.assertIn("usermod -aG docker kim", self.calls())

    def test_nobody_is_told_of_a_group_they_are_not_in(self):
        sudo = self.dir / "bin/sudo"
        fails = '#!/bin/bash\n[ "$1" = usermod ] && exit 10\n'
        sudo.write_text(sudo.read_text().replace("#!/bin/bash\n", fails, 1))
        self.start("--server")
        self.assertEqual(self.end(), 0, self.screen)
        self.assertNotIn("You were added", self.screen)
        self.assertIn("couldn't be added to the 'docker' group", self.screen)

    def test_uninstalling_stops_a_server_run_by_podman(self):
        file = self.dir / "home/.local/share/hometube/invidious/docker-compose.yml"
        file.parent.mkdir(parents=True)
        file.write_text("services: {}\n")
        # A computer without Docker, whatever this one has.
        few = self.dir / "few"
        few.mkdir()
        for tool in Path("/usr/bin").iterdir():
            if not re.match("docker|podman", tool.name):
                (few / tool.name).symlink_to(tool)
        (self.dir / "bin/docker").unlink()
        podman = self.dir / "bin/podman"
        podman.write_text('#!/bin/bash\necho "podman $COMPOSE_PROJECT_NAME$*" >>"$FAKE/calls"\n')
        podman.chmod(0o755)
        self.start("--uninstall", path=f"{self.dir}/bin:{few}")
        self.assertEqual(self.end(), 0, self.screen)
        self.assertIn(f"podman compose -f {file} down", self.calls())

    def dead_source(self):
        (self.dir / "update").write_text(
            f"E: The repository '{GONE}' does not have a Release file.\n"
        )
        (self.dir / "update-code").write_text("100")

    def test_a_dead_package_source_does_not_stop_it(self):
        self.dead_source()
        for how in ([], ["--build"]):
            with self.subTest(how=how):
                self.start("--no-server", *how)
                self.assertEqual(self.end(), 0, self.screen)
                self.assertIn("Done. Open HomeTube", self.screen)

    def test_a_dead_package_source_is_named_when_installing_fails(self):
        self.dead_source()
        (self.dir / "missing").write_text("install")
        self.start("--no-server")
        self.assertEqual(self.end(), 1, self.screen)
        self.assertIn(GONE, self.screen.split("Error:")[-1])
        self.assertIn("nothing to do with HomeTube", self.screen)

    def test_a_dead_package_source_is_named_when_docker_fails(self):
        self.dead_source()
        (self.dir / "missing").write_text("docker")
        self.start("--server")
        self.assertEqual(self.end(), 0, self.screen)
        self.assertIn(GONE, self.screen.split("Worth knowing")[1])

    def test_no_package_source_is_blamed_without_reason(self):
        (self.dir / "missing").write_text("install")
        self.start("--no-server")
        self.assertEqual(self.end(), 1, self.screen)
        self.assertNotIn("nothing to do with HomeTube", self.screen)


if __name__ == "__main__":
    unittest.main()
