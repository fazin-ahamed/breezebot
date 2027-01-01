# Private, disposable browser profile. Only the pinned public origin is reachable.
import base64, ipaddress, socket, sys, tempfile, subprocess, urllib.parse
from html.parser import HTMLParser
class Page(HTMLParser):
    def __init__(self, url):
        super().__init__()
        self.url = url
        self.skip = self.head = 0
        self.text, self.headings, self.links, self.tables = [], [], [], []
        self.anchor = self.row = None

    def handle_starttag(self, tag, attrs):
        if tag in ('script','style','noscript','template'): self.skip += 1
        if self.skip: return
        if tag in ('title','h1','h2','h3'): self.head += 1
        if tag == 'tr': self.row = []
        if tag in ('th','td') and self.row is not None: self.row.append([])
        if tag == 'a':
            self.anchor = (dict(attrs).get('href'), [])

    def handle_endtag(self, tag):
        if tag in ('script','style','noscript','template'): self.skip = max(0,self.skip-1)
        if self.skip: return
        if tag in ('title','h1','h2','h3'): self.head = max(0,self.head-1)
        if tag == 'tr' and self.row:
            self.tables.append(' | '.join(' '.join(cell) for cell in self.row))
            self.row = None
        if tag == 'a' and self.anchor:
            href, label = self.anchor
            self.anchor = None
            if not href or href.startswith('#') or len(href)>1600 or chr(92) in href: return
            try:
                link = urllib.parse.urljoin(self.url,href)
                parts = urllib.parse.urlsplit(link)
                if (parts.scheme=='https' and parts.hostname and parts.username is None
                        and parts.port in (None,443) and len(link)<=1600):
                    self.links.append((' '.join(label),link))
            except ValueError:
                pass

    def handle_data(self,data):
        text = ' '.join(data.split())
        if self.skip or not text: return
        self.text.append(text)
        if self.head: self.headings.append(text)
        if self.anchor: self.anchor[1].append(text)
        if self.row: self.row[-1].append(text)

    def target(self, query):
        origin = urllib.parse.urlsplit(self.url).netloc
        matches = {link for label,link in self.links if label.casefold()==query.casefold()
                   and urllib.parse.urlsplit(link).netloc==origin}
        return matches.pop() if len(matches)==1 else None

    def extract(self,mode,query):
        if mode=='links':
            return list(dict.fromkeys((label+' · ' if label else '')+link for label,link in self.links))
        if mode=='find':
            import re
            text=' '.join(self.text)
            end=0
            hits=[]
            for m in re.finditer(re.escape(' '.join(query.split())),text,re.I):
                if m.start()<end: continue
                end=m.end()+140
                hits.append(text[max(0,m.start()-80):end])
                if len(hits)==6: break
            return hits or ['No matching text on this page.']
        return {'text':self.text, 'headings':self.headings, 'tables':self.tables}[mode]

def main():
    import http.server, threading, select
    url = base64.b64decode(sys.argv[1]).decode()
    mode = sys.argv[2]
    query = base64.b64decode(sys.argv[3]).decode()
    host = urllib.parse.urlsplit(url).hostname
    addr = socket.getaddrinfo(host,443,socket.AF_INET,socket.SOCK_STREAM)[0][4][0]
    ip = ipaddress.ip_address(addr)
    if not ip.is_global or ip.is_multicast or ip.is_reserved:
        raise ValueError("public hosts only")

    class Proxy(http.server.BaseHTTPRequestHandler):
        def log_message(self,*args): pass
        def do_CONNECT(self):
            if self.path != host+':443':
                self.send_error(403)
                return
            with socket.create_connection((addr,443),6) as peer:
                self.send_response(200)
                self.end_headers()
                while True:
                    ready,_,_=select.select([self.connection,peer],[],[],10)
                    if not ready: return
                    for src in ready:
                        data=src.recv(16384)
                        if not data: return
                        (peer if src is self.connection else self.connection).sendall(data)
    proxy=http.server.ThreadingHTTPServer(('127.0.0.1',0),Proxy)
    threading.Thread(target=proxy.serve_forever,daemon=True).start()

    def read(url):
        with tempfile.TemporaryDirectory() as profile, tempfile.TemporaryFile() as out:
            subprocess.run(['chromium','--headless','--disable-gpu','--disable-background-networking',
                '--disable-quic','--disable-extensions','--proxy-bypass-list=<-loopback>',
                '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
                '--host-resolver-rules=MAP * ~NOTFOUND,EXCLUDE 127.0.0.1',
                '--proxy-server=http://127.0.0.1:'+str(proxy.server_port),
                '--user-data-dir='+profile,'--dump-dom',url],check=True,timeout=30,stdout=out,stderr=subprocess.DEVNULL)
            out.seek(0)
            page=Page(url)
            page.feed(out.read(1500000).decode('utf8','replace'))
        text=' '.join(page.text)
        if not text or 'ERR_' in text or 'Your connection is not private' in text: raise ValueError("no page")
        return page
    page=read(url)
    if mode=='follow':
        target=page.target(query)
        if not target:
            print("No unique same-site link with that label. Try links first.")
            return
        page=read(target)
        print(target[:320])
        mode='text'
    print(('\n'.join(page.extract(mode,query)) or 'No entries on this page.')[:1750])

if __name__=='__main__':
    main()
