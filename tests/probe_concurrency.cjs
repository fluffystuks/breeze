// node tests/probe_concurrency.cjs PATH_TO_MIHOMO PATH_TO_MEOWZ
// Requires Node 20+ and OpenSSL on PATH. Only loopback, no TUN or subscription.
const { spawn, execFileSync } = require("node:child_process");
const { generateKeyPairSync, randomUUID } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const tls = require("node:tls");
const { setTimeout: wait } = require("node:timers/promises");

const host = "127.0.0.1";
const uuid = randomUUID();
const key = generateKeyPairSync("x25519").privateKey.export({format: "jwk"});
const names = Array.from({length: 457}, (_, i) => "n" + i);
const workers = 64;
const common = `log-level: error
tun: {enable: false}
dns: {enable: false}
rules: ["MATCH,DIRECT"]
`;

async function listen(server) {
  server.listen(0, host);
  await once(server, "listening");
  return server.address().port;
}

async function freePort() {
  const server = http.createServer();
  const port = await listen(server);
  await new Promise(resolve => server.close(resolve));
  return port;
}

async function withCore(binary, dir, config, run) {
  fs.mkdirSync(dir);
  const file = path.join(dir, "config.yaml");
  fs.writeFileSync(file, common + config);
  const proc = spawn(binary, ["-d", dir, "-f", file], {
    cwd: dir, env: {...process.env, MIHOMO_DIR: dir}, stdio: "inherit"
  });
  await once(proc, "spawn");
  try {
    await wait(800);
    if (proc.exitCode !== null) throw Error(binary + " failed to start");
    await run();
  } finally {
    if (proc.exitCode === null && proc.signalCode === null) {
      const exited = once(proc, "exit");
      proc.kill();
      await exited;
    }
  }
}

function get(port, endpoint) {
  return new Promise((resolve, reject) => {
    const req = http.get({host, port, path: endpoint}, res => {
      let body = "";
      res.on("data", chunk => body += chunk);
      res.on("error", reject);
      res.on("end", () => {
        try { resolve(JSON.parse(body)); } catch (e) { reject(e); }
      });
    });
    req.setTimeout(6000, () => req.destroy(Error("controller timeout")));
    req.on("error", reject);
  });
}

async function benchmark(dir, mihomo, meowz) {
  execFileSync("openssl", ["req", "-x509", "-newkey", "ec", "-pkeyopt",
    "ec_paramgen_curve:prime256v1", "-nodes", "-days", "1", "-subj",
    "/CN=example.com", "-keyout", "key.pem", "-out", "cert.pem"], {cwd: dir});
  const dest = tls.createServer({
    cert: fs.readFileSync(path.join(dir, "cert.pem")),
    key: fs.readFileSync(path.join(dir, "key.pem")),
    ALPNProtocols: ["http/1.1"]
  }, socket => socket.on("error", () => {}));
  let lag = 0, active = 0, peak = 0;
  const target = http.createServer(async (_, res) => {
    peak = Math.max(peak, ++active);
    await wait(lag);
    active--;
    res.writeHead(204).end();
  });
  try {
    const destPort = await listen(dest);
    const targetPort = await listen(target);
    const proxyPort = await freePort();
    const listener = `listeners:
  - name: test
    type: vless
    listen: ${host}
    port: ${proxyPort}
    users:
      - username: test
        uuid: ${uuid}
        flow: xtls-rprx-vision
    reality-config:
      dest: ${host}:${destPort}
      private-key: "${key.d}"
      short-id: ["0123456789abcdef"]
      server-names: ["example.com"]
`;
    const proxies = names.map(name => "  - " + JSON.stringify({
      name, type: "vless", server: host, port: proxyPort, uuid, tls: true,
      servername: "example.com", flow: "xtls-rprx-vision", "client-fingerprint": "chrome",
      "reality-opts": {"public-key": key.x, "short-id": "0123456789abcdef"}
    })).join("\n");
    const url = encodeURIComponent(`http://${host}:${targetPort}/generate_204`);
    await withCore(mihomo, path.join(dir, "server"), listener, async () => {
      for (const [label, binary] of Object.entries({mihomo, meowz})) {
        const port = await freePort();
        const config = `external-controller: ${host}:${port}\nproxies:\n${proxies}\n`;
        await withCore(binary, path.join(dir, label), config, async () => {
          console.log(label, await get(port, "/version"));
          for (lag of [0, 450]) {
            peak = 0;
            let next = 0, done = 0, ok = 0;
            const start = performance.now();
            async function worker() {
              while (next < names.length) {
                const name = names[next++];
                const result = await get(port, `/proxies/${name}/delay?url=${url}&timeout=3000`);
                if (performance.now() - start <= 4000) done++;
                if (result.delay > 0) ok++;
              }
            }
            await Promise.all(Array.from({length: workers}, worker));
            const totalMs = Math.round(performance.now() - start);
            console.log({lag, peak, within4s: done, ok, totalMs});
            if (ok !== names.length) process.exitCode = 1;
          }
        });
      }
    });
  } finally {
    target.close();
    dest.close();
  }
}

if (process.argv.length !== 4) throw Error("Expected paths to mihomo and meowz");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "probe-"));
benchmark(tmp, path.resolve(process.argv[2]), path.resolve(process.argv[3]))
  .finally(() => fs.rmSync(tmp, {recursive: true, force: true, maxRetries: 3}));
