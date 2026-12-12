#!/usr/bin/env python3
"""Throwaway test servers for Challenger's server support – on 127.0.0.1 only.

    python3 -m venv venv && venv/bin/pip install asyncssh pyftpdlib pyopenssl
    venv/bin/python scripts/remote-test-servers.py <empty folder>

Starts, each with its own folder below <empty folder>:
  SFTP  (asyncssh, chrooted SFTP)
  SCP   (asyncssh without SFTP: shell commands + the system's scp, like a
         server that only allows scp/ssh)
  FTP   (pyftpdlib)
  FTPS  (pyftpdlib, explicit TLS with a self-signed certificate)
  SFTP_KEY / SCP_KEY  (like SFTP / SCP, but only SSH keys, no password –
         like Home Assistant)

For the key servers it makes test keys with ssh-keygen in <folder>/keys
(KEY: ed25519, KEY_ENC: ed25519 with passphrase KEY_PASS, KEY_RSA: RSA in
PEM format, KEY_OTHER: not authorized) plus ssh_dir/id_ed25519 (= KEY) for
the automatic search, and starts its own ssh-agent (AGENT socket) holding
KEY_AGENT. The user's own keys and agent are never used.

User name and a random password are generated on every start. The script
prints them with the ports as CHALLENGER_TEST_* lines (for
`cargo test -- --ignored remote`), then serves until it is stopped.
"""

import asyncio
import os
import secrets
import signal
import subprocess
import sys
import threading
import time

import asyncssh
from pyftpdlib.authorizers import DummyAuthorizer
from pyftpdlib.handlers import FTPHandler, TLS_FTPHandler
from pyftpdlib.servers import FTPServer

HOST = "127.0.0.1"
USER = "challenger-test"
PASSWORD = secrets.token_urlsafe(12)


class KeyOnlyServer(asyncssh.SSHServer):
    """Public keys only (authorized_client_keys given to create_server)."""

    def begin_auth(self, username):
        return True

    def password_auth_supported(self):
        return False

    def kbdint_auth_supported(self):
        return False


class PasswordServer(asyncssh.SSHServer):
    def begin_auth(self, username):
        return True

    def password_auth_supported(self):
        return True

    def validate_password(self, username, password):
        return username == USER and secrets.compare_digest(password, PASSWORD)


def shell_handler(root):
    """Runs exec requests with /bin/sh in `root` (SCP server)."""

    async def handle(process):
        if not process.command:
            process.exit(1)
            return
        proc = await asyncio.create_subprocess_shell(
            process.command, cwd=root,
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)

        async def pump_in():
            try:
                while True:
                    data = await process.stdin.read(65536)
                    if not data:
                        break
                    proc.stdin.write(data)
                    await proc.stdin.drain()
            except Exception:
                pass
            finally:
                proc.stdin.close()

        async def pump_out(src, dst):
            while True:
                data = await src.read(65536)
                if not data:
                    break
                try:
                    dst.write(data)
                except Exception:
                    pass  # client closed the channel early (cancelled transfer)

        feeder = asyncio.ensure_future(pump_in())
        await asyncio.gather(pump_out(proc.stdout, process.stdout), pump_out(proc.stderr, process.stderr))
        code = await proc.wait()
        feeder.cancel()
        # An exception escaping here would make asyncssh drop the whole connection.
        try:
            process.exit(code)
        except Exception:
            pass

    return handle


def make_keys(base):
    d = os.path.join(base, "keys")
    os.makedirs(d, exist_ok=True)
    passphrase = secrets.token_urlsafe(9)

    def gen(name, *args):
        path = os.path.join(d, name)
        subprocess.run(["ssh-keygen", "-q", "-C", "challenger-test", "-f", path, *args], check=True)
        return path

    keys = {
        "KEY": gen("key", "-t", "ed25519", "-N", ""),
        "KEY_ENC": gen("key_enc", "-t", "ed25519", "-N", passphrase),
        "KEY_RSA": gen("key_rsa", "-t", "rsa", "-b", "3072", "-m", "PEM", "-N", ""),
        "KEY_AGENT": gen("key_agent", "-t", "ed25519", "-N", ""),
        "KEY_OTHER": gen("key_other", "-t", "ed25519", "-N", ""),
    }
    with open(os.path.join(d, "authorized_keys"), "w") as f:
        for name in ("KEY", "KEY_ENC", "KEY_RSA", "KEY_AGENT"):
            f.write(open(keys[name] + ".pub").read())
    # A stand-in for ~/.ssh with the usual file name.
    ssh_dir = os.path.join(d, "ssh_dir")
    os.makedirs(ssh_dir, exist_ok=True)
    for ext in ("", ".pub"):
        with open(keys["KEY"] + ext) as src, open(os.path.join(ssh_dir, "id_ed25519" + ext), "w") as dst:
            dst.write(src.read())
    os.chmod(os.path.join(ssh_dir, "id_ed25519"), 0o600)
    # Our own agent with only KEY_AGENT in it.
    sock = os.path.join(d, "agent.sock")
    agent = subprocess.Popen(["ssh-agent", "-D", "-a", sock], stdout=subprocess.DEVNULL)
    for _ in range(50):
        if os.path.exists(sock):
            break
        time.sleep(0.1)
    subprocess.run(["ssh-add", "-q", keys["KEY_AGENT"]], check=True, env={**os.environ, "SSH_AUTH_SOCK": sock})
    keys.update(KEY_PASS=passphrase, SSH_DIR=ssh_dir, AGENT=sock)
    return keys, os.path.join(d, "authorized_keys"), agent


async def start_ssh(base, authorized):
    key = asyncssh.generate_private_key("ssh-ed25519")
    sftp_root = os.path.join(base, "sftp")
    scp_root = os.path.join(base, "scp")
    os.makedirs(sftp_root, exist_ok=True)
    os.makedirs(scp_root, exist_ok=True)
    sftp = await asyncssh.create_server(
        PasswordServer, HOST, 0, server_host_keys=[key],
        sftp_factory=lambda chan: asyncssh.SFTPServer(chan, chroot=sftp_root.encode()))
    scp = await asyncssh.create_server(
        PasswordServer, HOST, 0, server_host_keys=[key],
        process_factory=shell_handler(scp_root), encoding=None)
    sftp_key = await asyncssh.create_server(
        KeyOnlyServer, HOST, 0, server_host_keys=[key], authorized_client_keys=authorized,
        sftp_factory=lambda chan: asyncssh.SFTPServer(chan, chroot=sftp_root.encode()))
    scp_key = await asyncssh.create_server(
        KeyOnlyServer, HOST, 0, server_host_keys=[key], authorized_client_keys=authorized,
        process_factory=shell_handler(scp_root), encoding=None)
    port = lambda s: s.sockets[0].getsockname()[1]
    return port(sftp), port(scp), scp_root, port(sftp_key), port(scp_key)


def start_ftp(base):
    ftp_root = os.path.join(base, "ftp")
    ftps_root = os.path.join(base, "ftps")
    os.makedirs(ftp_root, exist_ok=True)
    os.makedirs(ftps_root, exist_ok=True)
    cert = os.path.join(base, "ftps-cert.pem")
    keyfile = os.path.join(base, "ftps-key.pem")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                    "-subj", "/CN=127.0.0.1", "-keyout", keyfile, "-out", cert],
                   check=True, capture_output=True)

    def handler(cls, root):
        auth = DummyAuthorizer()
        auth.add_user(USER, PASSWORD, root, perm="elradfmwMT")
        attrs = {"authorizer": auth, "banner": "Challenger test server"}
        if cls is TLS_FTPHandler:
            attrs.update(certfile=cert, keyfile=keyfile)
        return type("H", (cls,), attrs)

    ftp = FTPServer((HOST, 0), handler(FTPHandler, ftp_root))
    ftps = FTPServer((HOST, 0), handler(TLS_FTPHandler, ftps_root))
    # Both servers share pyftpdlib's IOLoop: one serve_forever runs them.
    threading.Thread(target=ftp.serve_forever, kwargs={"handle_exit": False}, daemon=True).start()
    return ftp.address[1], ftps.address[1]


async def main(base):
    os.makedirs(base, exist_ok=True)
    keys, authorized, agent = make_keys(base)
    sftp_port, scp_port, scp_root, sftp_key_port, scp_key_port = await start_ssh(base, authorized)
    ftp_port, ftps_port = start_ftp(base)
    print(f"CHALLENGER_TEST_USER={USER}")
    print(f"CHALLENGER_TEST_PASS={PASSWORD}")
    print(f"CHALLENGER_TEST_SFTP={HOST}:{sftp_port}")
    print(f"CHALLENGER_TEST_SCP={HOST}:{scp_port}")
    print(f"CHALLENGER_TEST_SCP_ROOT={scp_root}")
    print(f"CHALLENGER_TEST_FTP={HOST}:{ftp_port}")
    print(f"CHALLENGER_TEST_FTPS={HOST}:{ftps_port}")
    print(f"CHALLENGER_TEST_SFTP_KEY={HOST}:{sftp_key_port}")
    print(f"CHALLENGER_TEST_SCP_KEY={HOST}:{scp_key_port}")
    for name, value in keys.items():
        print(f"CHALLENGER_TEST_{name}={value}")
    print(f"CHALLENGER_TEST_DIR={base}", flush=True)
    # Stopped with SIGTERM / Ctrl-C: end the agent too.
    stop = asyncio.Event()
    for sig in (signal.SIGTERM, signal.SIGINT):
        asyncio.get_running_loop().add_signal_handler(sig, stop.set)
    try:
        await stop.wait()
    finally:
        agent.terminate()


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    asyncio.run(main(os.path.abspath(sys.argv[1])))
