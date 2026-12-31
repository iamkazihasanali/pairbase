#!/usr/bin/env bash
# Runs Pairbase for working on it: saving a file in crates/pairbase-app/ui shows up in
# the open window. After a change to the Rust code, stop it with Ctrl+C and run it again.
# It opens your real connections. For an empty app: PAIRBASE_DIR=/some/folder scripts/dev.sh
set -euo pipefail
cd "$(dirname "$0")/.."
# A fixed one, because the app is compiled with it.
port=1430

python3 -I - "$port" <<'EOF' &
import functools, hashlib, http.server, json, pathlib, sys, time

UI = pathlib.Path("crates/pairbase-app/ui").resolve()
CSP = json.loads(UI.with_name("tauri.conf.json").read_text())["app"]["security"]["csp"]
PORT = int(sys.argv[1])

# Styles are swapped in place. Anything else loads the page again.
WATCH = b"""
(async () => {
  let seen = null;
  for (;;) {
    try {
      const now = await (await fetch('/dev/state?seen=' + (seen ? seen.all : ''))).json();
      if (seen && now.page != seen.page) {
        // Edits that weren't saved are gone then, so closing shouldn't ask about them.
        await window.__TAURI__?.core.invoke('unsaved', { left: false }).catch(() => {});
        return location.reload();
      }
      if (seen && now.css != seen.css)
        for (const l of document.querySelectorAll('link[rel=stylesheet]')) l.href = l.href.split('?')[0] + '?' + now.css;
      seen = now;
    } catch { await new Promise(r => setTimeout(r, 1000)); }
  }
})();
"""


def state():
    css, page = hashlib.sha1(), hashlib.sha1()
    for file in sorted(UI.rglob("*")):
        try:
            if file.is_file() and not file.name.startswith("."):
                (css if file.suffix == ".css" else page).update(b"%s\0%s\0" % (str(file).encode(), file.read_bytes()))
        except FileNotFoundError:
            pass  # Editors often save by replacing the file.
    css, page = css.hexdigest(), page.hexdigest()
    return {"css": css, "page": page, "all": css + page}


class Page(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        path, _, query = self.path.partition("?")
        if path == "/dev/state":
            # Answers when something changes, or after a while.
            for _ in range(100):
                now = state()
                if query != "seen=" + now["all"]:
                    break
                time.sleep(0.25)
            self.reply("application/json", json.dumps(now).encode())
        elif path == "/dev/watch.js":
            self.reply("text/javascript", WATCH)
        elif path in ("/", "/index.html"):
            page = (UI / "index.html").read_bytes()
            self.reply("text/html; charset=utf-8", page.replace(b"</body>", b'<script src="/dev/watch.js"></script></body>'))
        else:
            super().do_GET()

    def reply(self, kind, body):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        # The same rules as in the finished app, so that what they block is noticed here.
        self.send_header("Content-Security-Policy", CSP.replace("connect-src", "connect-src 'self'"))
        super().end_headers()

    def log_message(self, *_):
        pass


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, *_):
        pass  # The window closed or loaded the page again.


try:
    server = Server(("127.0.0.1", PORT), functools.partial(Page, directory=UI))
except OSError as e:
    sys.exit(f"Port {PORT} can't be used, maybe because scripts/dev.sh is already running: {e}")
server.serve_forever()
EOF
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
sleep 0.5
kill -0 "$server" 2>/dev/null || exit 1

# Only this run looks for the server. Every other build keeps the UI inside the app.
TAURI_CONFIG="{\"build\":{\"devUrl\":\"http://127.0.0.1:$port\"}}" cargo build -p pairbase-app
# The Dock names a program that isn't in an .app after its file, so it runs as Pairbase.
# macOS stops a program whose file was overwritten in place, so it is a new file.
rm -f target/debug/Pairbase
cp target/debug/pairbase-app target/debug/Pairbase
# Signed as you, if .env names your certificate (see release.sh). Without that, macOS
# takes every build for a new app, and "Always Allow" for the keychain is forgotten.
# shellcheck disable=SC1091
identity="$(if [ -f .env ]; then . ./.env; fi; echo "${APPLE_SIGNING_IDENTITY:--}")"
if command -v codesign >/dev/null; then
  codesign --force --timestamp=none --identifier app.pairbase.desktop --sign "$identity" target/debug/Pairbase
fi
target/debug/Pairbase
