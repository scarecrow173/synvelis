"""Disposable QA only: Windows runner creates and deletes only run-unique test credentials."""
import base64
import hashlib
import http.client
import os
from pathlib import Path
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.request
import uuid
import zipfile

def build():
    # This is only a test harness: do not edit/publish either SDK pin. Check
    # the complete dependency inventory, not merely a hand-picked package.
    product_lock = Path("Cargo.lock")
    before = tomllib.loads(product_lock.read_text("utf-8"))
    manifest = Path("crates/synvelis-app/Cargo.toml")
    marker = "[dev-dependencies]\n"
    content = manifest.read_text("utf-8")
    assert content.count(marker) == 1
    manifest.write_text(content.replace(marker, marker+'base64 = "=0.22.1"\n'), encoding="utf-8")
    source = Path("docker/webdav-probe/src/main.rs")
    example = manifest.parent / "examples" / "syn90_webdav.rs"
    example.parent.mkdir(exist_ok=True)
    shutil.copyfile(source, example)
    assert source.read_bytes() == example.read_bytes()
    subprocess.run(["cargo","metadata","--format-version","1"],stdout=subprocess.DEVNULL,check=True)
    after = tomllib.loads(product_lock.read_text("utf-8"))
    def inventory(lock):
        return {(p["name"],p["version"],p.get("source")):dict(p) for p in lock["package"]}
    a,b=inventory(before),inventory(after)
    assert a.keys()==b.keys(), "an SDK, GPUI or another locked package changed"
    key=next(k for k in a if k[0]=="synvelis-app")
    added=set(b[key]["dependencies"])-set(a[key]["dependencies"])
    assert added in ({"base64"},{"base64 0.22.1"}), added
    b[key]["dependencies"]=[dep for dep in b[key]["dependencies"] if dep not in added]
    assert a==b, "dependency change outside the one test-harness edge"
    subprocess.run(["cargo","build","--locked","--profile","ci","-p","synvelis-app","--example","syn90_webdav"],check=True)
    print("Exact probe source; identical complete product package inventory, RF/GPUI revisions and all edges except one test-only base64 edge.")

def run():
    exe=(Path("target")/"ci"/"examples"/"syn90_webdav.exe").resolve()
    assert exe.is_file()
    sample=Path("docker/webdav/data/library/verified-playback.wav")
    assert sample.read_bytes()[:4]==b"RIFF"
    with tempfile.TemporaryDirectory() as dirname:
        root=Path(dirname)
        www=root/"www"
        (www/"library").mkdir(parents=True)
        shutil.copyfile(sample,www/"library"/sample.name)
        url="https://github.com/rclone/rclone/releases/download/v1.72.1/rclone-v1.72.1-windows-amd64.zip"
        archive=root/"rclone.zip"; urllib.request.urlretrieve(url,archive)
        assert hashlib.sha256(archive.read_bytes()).hexdigest()=="ab532febe55e4dd1229588a7ff1d22d76df390de729379da1e6d5c5ea5ae4c32"
        serverexe=root/"rclone.exe"
        with zipfile.ZipFile(archive) as z:
            serverexe.write_bytes(z.read("rclone-v1.72.1-windows-amd64/rclone.exe"))
        def openssl(*args):
            subprocess.run(["openssl",*args],cwd=root,check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        for name in ["ca","foreign"]:
            openssl("req","-x509","-newkey","rsa:2048","-nodes","-sha256","-days","2","-subj","/CN=SynvelisQA"+name,"-addext","basicConstraints=critical,CA:true","-addext","keyUsage=critical,keyCertSign,cRLSign","-keyout",name+".key","-out",name+".pem")
        openssl("req","-newkey","rsa:2048","-nodes","-sha256","-subj","/CN=localhost","-keyout","server.key","-out","server.csr")
        (root/"server.ext").write_text("basicConstraints=critical,CA:false\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n",encoding="ascii")
        openssl("x509","-req","-in","server.csr","-CA","ca.pem","-CAkey","ca.key","-CAcreateserial","-days","2","-sha256","-extfile","server.ext","-out","server.pem")
        user="syn-qa"; password=secrets.token_urlsafe(32)
        auth="Basic "+base64.b64encode((user+":"+password).encode()).decode()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0)); port=sock.getsockname()[1]
        addr=f"127.0.0.1:{port}"
        clean=dict(os.environ,WEBDAV_URL="https://"+addr,WEBDAV_ROOT="/library",WEBDAV_CA=str(root/"ca.pem"),WEBDAV_FOREIGN_CA=str(root/"foreign.pem"))
        for key in ("WEBDAV_USER","WEBDAV_PASSWORD"): clean.pop(key,None)
        bootstrap=dict(clean,WEBDAV_USER=user,WEBDAV_PASSWORD=password)
        key="synvelis-ci-"+uuid.uuid4().hex; wrong=key+"-wrong"; missing=key+"-absent"
        def probe(*args,provision=False):
            p=subprocess.run([str(exe),*map(str,args)],env=bootstrap if provision else clean,capture_output=True)
            out=p.stdout+p.stderr
            assert password.encode() not in out and auth.encode() not in out,"test credential in probe output"
            print(out.decode("utf-8",errors="replace"),flush=True)
            if p.returncode!=0: raise RuntimeError("probe failed: "+str(args[0]))
            return out
        sslctx=ssl.create_default_context(cafile=str(root/"ca.pem"))
        def request(method,path,headers):
            c=http.client.HTTPSConnection("127.0.0.1",port,context=sslctx,timeout=5)
            try:
                c.request(method,path,headers=headers); r=c.getresponse()
                return r.status,r.getheader("etag"),r.read()
            finally: c.close()
        server=subprocess.Popen([str(serverexe),"serve","webdav",str(www),"--read-only","--addr",addr,"--cert",str(root/"server.pem"),"--key",str(root/"server.key"),"--user",user,"--pass",password,"--etag-hash","SHA-256","--config",str(root/"empty.conf")],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        path="/library/"+sample.name
        def stop():
            if server.poll() is None: server.terminate()
            server.wait(timeout=20)
        try:
            for _ in range(50):
                if server.poll() is not None: raise RuntimeError("loopback WebDAV server exited")
                try:
                    if request("GET",path,{})[0]==401: break
                except OSError: pass
                time.sleep(.2)
            else: raise RuntimeError("server never returned unauthenticated 401")
            status,etag,body=request("GET",path,{"Authorization":auth})
            assert status==200 and etag and etag.startswith('"') and etag.endswith('"') and body==sample.read_bytes()
            assert request("GET",path,{"Authorization":auth,"If-Match":'"other-version"'})[0]==412
            sr,_,prefix=request("GET",path,{"Authorization":auth,"If-Match":etag,"Range":"bytes=0-15"})
            assert sr==206 and prefix==body[:16]
            print("Real TLS WebDAV preflight: 401, strong ETag, wrong If-Match 412, pinned Range 206",flush=True)
            probe("credential-check",missing,"credential-missing")
            probe("credential-provision",wrong,"wrong",provision=True)
            probe("credential-check",wrong,"auth-expired")
            probe("credential-provision",key,"correct",provision=True)
            probe("credential-check",key,"success")
            scratch=root/"online"; scratch.mkdir()
            online=probe("online",scratch,key)
            assert b"verified import:" in online and b"foreign CA rejected:" in online
            probe("credential-revoke",key)
            probe("credential-check",key,"auth-expired")
            probe("credential-cleanup",key,wrong,missing)
            probe("credential-check",key,"credential-missing")
            stop()
            with socket.socket() as s:
                s.settimeout(1); assert s.connect_ex(("127.0.0.1",port))!=0
            # Remove every server and staging byte; only move verified project
            # storage into a new location for the independent offline process.
            shutil.rmtree(www)
            offline=root/"relocated"; offline.mkdir()
            for folder in ["media","bundle"]: shutil.move(scratch/folder,offline/folder)
            shutil.rmtree(scratch)
            for f in offline.rglob("*"):
                if f.is_file():
                    raw=f.read_bytes()
                    assert password.encode() not in raw and auth.encode() not in raw
            out=probe("offline",offline)
            assert b"sample-exact 2ch x 1536 frames" in out
        finally:
            stop()
            probe("credential-cleanup",key,wrong,missing)
if __name__=="__main__":
    {"build":build,"run":run}[sys.argv[1]]()
