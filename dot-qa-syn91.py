"""Temporary Windows Git smart HTTP and independent playback QA. Isolated fixture only."""
import base64
import hashlib
import http.client
import os
from pathlib import Path
import secrets
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit
import tomllib
import uuid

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
    source = Path("dot-qa-syn91.rs")
    example = manifest.parent / "examples" / "syn91_git.rs"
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
    subprocess.run(["cargo","build","--locked","--profile","ci","-p","synvelis-app","--example","syn91_git"],check=True)
    print("QA-only probe source; identical complete product package inventory, RF/GPUI revisions and all edges except one test-only base64 edge.")


def run():
    exe=(Path("target")/"ci"/"examples"/"syn91_git.exe").resolve()
    assert exe.is_file()
    original=Path("docker/webdav/data/library/verified-playback.wav").read_bytes()
    assert original[:4]==b"RIFF" and len(original)==4140
    # A distinct, still-valid PCM WAV replacing the earlier take at the same path.
    replacement=bytearray(original)
    replacement[1280] ^= 0x40
    with tempfile.TemporaryDirectory() as name:
        root=Path(name)
        repo=root/"source.git"
        work=root/"seed-worktree"
        isolated=dict(os.environ,GIT_CONFIG_NOSYSTEM="1",GIT_CONFIG_GLOBAL=str(root/"empty.gitconfig"))
        Path(isolated["GIT_CONFIG_GLOBAL"]).write_text("",encoding="ascii")
        git=shutil.which("git")
        assert git is not None
        def invoke(*args,cwd=root):
            return subprocess.run([git,*args],cwd=cwd,env=isolated,check=True,capture_output=True).stdout.decode("utf-8").strip()
        print(invoke("--version"),flush=True)
        invoke("init","--bare","-b","main",str(repo))
        invoke("init","-b","main",str(work))
        for k,v in [("user.name","Synvelis QA"),("user.email","fixture@example.invalid"),("core.autocrlf","false"),("uploadpack.allowFilter","true"),("uploadpack.allowAnySHA1InWant","true"),("http.receivepack","false")]:
            invoke("config",k,v,cwd=repo)
            invoke("config",k,v,cwd=work)
        media=work/"verified-playback.wav"
        media.write_bytes(original)
        invoke("add",media.name,cwd=work)
        invoke("commit","-m","Original take",cwd=work)
        commit_a=invoke("rev-parse","HEAD",cwd=work)
        blob_a=invoke("rev-parse","HEAD:"+media.name,cwd=work)
        media.write_bytes(replacement)
        invoke("add",media.name,cwd=work)
        invoke("commit","-m","Replacement take",cwd=work)
        commit_b=invoke("rev-parse","HEAD",cwd=work)
        blob_b=invoke("rev-parse","HEAD:"+media.name,cwd=work)
        invoke("push",repo.as_posix(),"refs/heads/main:refs/heads/main",cwd=work)
        assert invoke("rev-parse","HEAD",cwd=repo)==commit_b
        assert commit_a!=commit_b and blob_a!=blob_b
        before=invoke("status","--porcelain=v1",cwd=work)
        assert before==""
        user="syn-qa"; password=secrets.token_urlsafe(32)
        auth="Basic "+base64.b64encode((user+":"+password).encode()).decode()
        wrongauth="Basic "+base64.b64encode((user+":"+password+"-wrong").encode()).decode()
        counters={"get":0,"post":0,"denied":0}
        class SmartHandler(BaseHTTPRequestHandler):
            # Bridge to the actual official git-http-backend. The fixture owns
            # only loopback auth/CGI framing; Git supplies the real pack protocol.
            def log_message(self,*args): pass
            def do_GET(self): self.handle_git()
            def do_POST(self): self.handle_git()
            def handle_git(self):
                path=urlsplit(self.path)
                if path.path not in ("/source.git/info/refs","/source.git/git-upload-pack"):
                    self.send_error(404); return
                if self.headers.get("Authorization")!=auth:
                    counters["denied"]+=1
                    self.send_response(401)
                    self.send_header("WWW-Authenticate",'Basic realm="synvelis-qa"')
                    self.send_header("Content-Length","0")
                    self.end_headers(); return
                if self.method_is_chunked():
                    self.send_error(400,"fixture expects bounded Content-Length"); return
                length=int(self.headers.get("Content-Length","0"))
                assert 0<=length<=2*1024*1024
                body=self.rfile.read(length)
                env=dict(isolated, GIT_PROJECT_ROOT=root.as_posix(), GIT_HTTP_EXPORT_ALL="1", REQUEST_METHOD=self.command, PATH_INFO=path.path, QUERY_STRING=path.query, CONTENT_LENGTH=str(length), CONTENT_TYPE=self.headers.get("Content-Type",""), REMOTE_USER=user, REMOTE_ADDR="127.0.0.1", SERVER_PROTOCOL=self.request_version)
                protocol=self.headers.get("Git-Protocol")
                if protocol:
                    env["HTTP_GIT_PROTOCOL"]=protocol
                    env["GIT_PROTOCOL"]=protocol
                result=subprocess.run([git,"http-backend"],env=env,input=body,cwd=root,capture_output=True,timeout=30)
                assert result.returncode==0, "git-http-backend failed"
                data=result.stdout
                separators=[(data.find(sep),sep) for sep in (b"\r\n\r\n",b"\n\n") if sep in data]
                _,separator=min(separators)
                head,payload=data.split(separator,1)
                status=200; headers=[]
                for line in head.decode("ascii").splitlines():
                    k,v=line.split(":",1)
                    if k.lower()=="status": status=int(v.strip().split(" ",1)[0])
                    elif k.lower() not in ("content-length","connection","transfer-encoding"):
                        headers.append((k,v.strip()))
                if status==200:
                    counters[self.command.lower()]+=1
                self.send_response(status)
                for k,v in headers: self.send_header(k,v)
                self.send_header("Content-Length",str(len(payload)))
                self.end_headers(); self.wfile.write(payload)
            def method_is_chunked(self):
                return self.headers.get("Transfer-Encoding") is not None
        server=ThreadingHTTPServer(("127.0.0.1",0), SmartHandler)
        server.timeout=5
        port=server.server_address[1]
        worker=threading.Thread(target=server.serve_forever,daemon=True)
        worker.start()
        clean=dict(isolated,GIT_QA_URL=f"http://127.0.0.1:{port}/source.git",GIT_QA_COMMIT_A=commit_a,GIT_QA_COMMIT_B=commit_b,GIT_QA_BLOB_A=blob_a,GIT_QA_BLOB_B=blob_b)
        for k in ("GIT_QA_USER","GIT_QA_PASSWORD"): clean.pop(k,None)
        bootstrap=dict(clean,GIT_QA_USER=user,GIT_QA_PASSWORD=password)
        key="synvelis-ci-"+uuid.uuid4().hex; wrong=key+"-wrong"; missing=key+"-absent"
        counter=0
        sensitive=(password.encode(),auth.encode(),wrongauth.encode())
        def probe(*args,provision=False):
            p=subprocess.run([str(exe),*map(str,args)],env=bootstrap if provision else clean,capture_output=True,timeout=160)
            out=p.stdout+p.stderr
            assert not any(value in out for value in sensitive),"synthetic credential in probe output"
            print(out.decode("utf-8",errors="replace"),flush=True)
            if p.returncode!=0: raise RuntimeError("probe failed: "+str(args[0]))
            return out
        def credentials(k,expected):
            nonlocal counter
            counter+=1
            probe("credential-check",k,expected,root/f"credential-mirror-{counter}")
        def remove_fixture(path):
            def retry(func, name, info):
                os.chmod(name, stat.S_IWRITE|stat.S_IREAD)
                func(name)
            shutil.rmtree(path,onerror=retry)
        closed=False
        def stop():
            nonlocal closed
            if not closed:
                server.shutdown(); server.server_close(); worker.join(timeout=10)
                assert not worker.is_alive()
                closed=True
        try:
            conn=http.client.HTTPConnection("127.0.0.1",port,timeout=10)
            try:
                conn.request("GET","/source.git/info/refs?service=git-upload-pack")
                r=conn.getresponse(); assert r.status==401; r.read()
            finally: conn.close()
            credentials(missing,"credential-missing")
            probe("credential-provision",wrong,"wrong",provision=True)
            credentials(wrong,"auth-expired")
            probe("credential-provision",key,"correct",provision=True)
            credentials(key,"success")
            scratch=root/"online"; scratch.mkdir()
            out=probe("online",scratch,key)
            assert b"Git smart HTTP Partial" in out and b"verified import:" in out
            expected_digest=hashlib.sha256(original).hexdigest()
            assert expected_digest.encode() in out
            assert b"verified fixed commit import, distinct HEAD bytes" in out
            assert counters["get"]>0 and counters["post"]>0 and counters["denied"]>=2, counters
            print("Smart HTTP request counts:",counters,flush=True)
            assert invoke("status","--porcelain=v1",cwd=work)==before
            assert invoke("rev-parse","HEAD",cwd=work)==commit_b
            assert invoke("rev-parse","HEAD",cwd=repo)==commit_b
            assert media.read_bytes()==replacement
            probe("credential-revoke",key)
            credentials(key,"auth-expired")
            probe("credential-cleanup",key,wrong,missing)
            credentials(key,"credential-missing")
            stop()
            with socket.socket() as sock:
                sock.settimeout(1); assert sock.connect_ex(("127.0.0.1",port))!=0
            # Remove the actual repository, both provider mirrors, all check
            # mirrors and staging before the fresh offline process starts.
            offline=root/"relocated"; offline.mkdir()
            for folder in ["bundle","media"]: shutil.move(scratch/folder,offline/folder)
            remove_fixture(scratch)
            remove_fixture(repo)
            remove_fixture(work)
            for mirror in root.glob("credential-mirror-*"): remove_fixture(mirror)
            for f in offline.rglob("*"):
                if f.is_file():
                    assert not any(v in f.read_bytes() for v in sensitive)
            print("Git source and derived mirrors removed; only moved bundle/media remain.",flush=True)
            out=probe("offline",offline)
            assert b"sample-exact 2ch x 1536 frames" in out and expected_digest.encode() in out
        finally:
            stop()
            probe("credential-cleanup",key,wrong,missing)
if __name__=="__main__":
    {"build":build,"run":run}[sys.argv[1]]()
