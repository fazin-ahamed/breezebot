"""Breezy's fixed Instabox actions. JSON on stdin, one small JSON result on stdout."""
import base64
import http.client
import ipaddress
import json
import os
import socket
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit

ROOT = "/opt/breezy-worker"
LIMIT = 700_000


def attachment(name, data):
    if not data or len(data) > LIMIT:
        raise ValueError("output too large or empty")
    return {"name": name, "data": base64.b64encode(data).decode("ascii")}


def media(args):
    op = args["op"]
    if op == "speak":
        # The model is local. No text goes to a speech service.
        cmd = [sys.executable, "-I", "-m", "piper", "-m", ROOT+"/en_US-lessac-medium.onnx", "-f", "voice.wav"]
        subprocess.run(cmd, input=args["text"].encode(), timeout=35, check=True, stdout=subprocess.DEVNULL)
        source = "voice.wav"
    else:
        source = "input"
        with open(source, "wb") as f:
            f.write(base64.b64decode(args["data"], validate=True))
    command = ["ffmpeg", "-v", "error", "-nostdin", "-threads", "2", "-protocol_whitelist", "file,pipe",
               "-format_whitelist", "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,mp3,wav,flac,aac,avi,mpeg,mpegts",
               "-i", source, "-t", "120", "-map_metadata", "-1"]
    if op == "gif":
        command += ["-an", "-vf", "fps=8,scale=300:-2", "-t", "3", "-f", "gif", "-"]
        return attachment("preview.gif", subprocess.check_output(command, timeout=20))
    if op == "transcribe":
        import vosk
        vosk.SetLogLevel(-1)
        pcm = subprocess.check_output(command+["-vn", "-ac", "1", "-ar", "16000", "-f", "s16le", "-"], timeout=15)
        if not pcm:
            raise ValueError("no audio")
        rec = vosk.KaldiRecognizer(vosk.Model(ROOT+"/en"), 16000)
        parts = []
        for i in range(0, len(pcm), 8000):
            if rec.AcceptWaveform(pcm[i:i+8000]):
                parts.append(json.loads(rec.Result())["text"])
        parts.append(json.loads(rec.FinalResult())["text"])
        return {"transcript": " ".join(parts).strip()[:6000], "seconds": len(pcm)/32000, "language": "en"}
    if op in ("speak", "mp3"):
        command += ["-vn", "-ac", "1", "-ar", "22050", "-b:a", "40k", "-f", "mp3", "-"]
        return attachment("voice.mp3", subprocess.check_output(command, timeout=25))
    raise ValueError("unsupported action")


def browser(args):
    from playwright.sync_api import sync_playwright
    # The browser has no direct network access. Each GET is resolved and pinned
    # independently, including document redirects, subframes and subresources.
    remaining = 10_000_000
    requests = 0

    def handle(route):
        nonlocal remaining, requests
        req = route.request
        requests += 1
        try:
            u = urlsplit(req.url)
            if (req.method != "GET" or u.scheme != "https" or u.port not in (None, 443)
                    or u.username is not None or not u.hostname or requests > 65
                    or remaining <= 0 or req.resource_type in ("media", "websocket", "eventsource")):
                return route.abort()
            host = u.hostname.encode("idna").decode()
            ips = [ipaddress.ip_address(x[4][0]) for x in socket.getaddrinfo(host, 443, socket.AF_INET, socket.SOCK_STREAM)]
            if not ips or any(not ip.is_global or ip.is_multicast for ip in ips):
                return route.abort()
            con = http.client.HTTPSConnection(host, timeout=4)
            con._create_connection = lambda *a, **kw: socket.create_connection((str(ips[0]), 443), 4)
            try:
                con.request("GET", (u.path or "/")+("?" + u.query if u.query else ""), headers={"User-Agent":"Breezy/1.0"})
                res = con.getresponse()
                data = res.read(min(2_000_000, remaining)+1)
                if len(data) > min(2_000_000, remaining):
                    return route.abort()
                remaining -= len(data)
                headers = {k.lower(): v for k, v in res.getheaders() if k.lower() in
                           ("content-type", "location", "content-encoding", "access-control-allow-origin", "content-security-policy")}
                route.fulfill(status=res.status, headers=headers, body=data)
            finally:
                con.close()
        except Exception:
            route.abort()

    with sync_playwright() as pw:
        client = pw.chromium.launch(executable_path="/usr/bin/chromium", args=[
            "--disable-background-networking", "--disable-quic", "--proxy-server=http://127.0.0.1:1",
            "--proxy-bypass-list=<-loopback>", "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"])
        try:
            context = client.new_context(service_workers="block", accept_downloads=False,
                                         viewport={"width": 390 if args.get("mobile") else 1280, "height": 850})
            context.route("**/*", handle)
            context.route_web_socket("**/*", lambda ws: ws.close())
            page = context.new_page()
            page.set_default_timeout(6000)
            response = page.goto(args["url"], wait_until="domcontentloaded", timeout=24000)
            if not response or response.status >= 400:
                raise ValueError("page unavailable")
            for label in args.get("links", []):
                link = page.get_by_role("link", name=label, exact=True)
                href = link.get_attribute("href")
                if not href or href.lower().startswith(("javascript:", "data:")):
                    raise ValueError("invalid link")
                link.click()
                page.wait_for_load_state("domcontentloaded")
            page.wait_for_timeout(400)
            if urlsplit(page.url).scheme != "https":
                raise ValueError("unexpected page")
            result = {"title":page.title()[:160], "url":page.url[:600],
                      "text":page.locator("body").inner_text()[:3000],
                      "links":page.locator("a[href]").evaluate_all("xs => xs.slice(0,20).map(a => a.innerText.slice(0,80))")}
            if args.get("capture"):
                result.update(attachment("page.jpg",page.screenshot(type="jpeg", quality=72, animations="disabled")))
            return result
        finally:
            client.close()


with tempfile.TemporaryDirectory() as folder:
    os.chdir(folder)
    os.environ.update(HOME=folder, TMPDIR=folder, OPENBLAS_NUM_THREADS="1", OMP_NUM_THREADS="2")
    args = json.load(sys.stdin)
    print(json.dumps(browser(args) if args["op"] == "browse" else media(args)))

