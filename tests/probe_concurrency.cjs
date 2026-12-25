// node tests/probe_concurrency.cjs PATH_TO_MIHOMO PATH_TO_MEOWZ
// Add --group before paths to test /group/delay during ordinary traffic.
// First binary serves REALITY. Remaining binaries run sequentially as clients.
// Requires Node 20+ and OpenSSL on PATH. Only loopback, no TUN or subscription.
const { spawn, execFileSync } = require("node:child_process");
const { generateKeyPairSync, randomUUID } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const http = require("node:http");
const net = require("node:net");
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

async function withCore(binary, dir, config, port, run) {
  fs.mkdirSync(dir);
  const file = path.join(dir, "config.yaml");
  fs.writeFileSync(file, common + config);
  const proc = spawn(binary, ["-d", dir, "-f", file], {
    cwd: dir, env: {...process.env, MIHOMO_DIR: dir}, stdio: "inherit"
  });
  await once(proc, "spawn");
  try {
    await ready(port);
    await wait(800);
    if (proc.exitCode !== null || proc.signalCode) throw Error(binary + " failed to start");
    await run(proc);
  } finally {
    if (proc.exitCode === null && proc.signalCode === null) {
      const exited = once(proc, "exit");
      proc.kill();
      await exited;
    }
  }
}

async function ready(port) {
  for (let i = 0; i < 80; i++) {
    const socket = net.connect(port, host);
    try {
      await once(socket, "connect");
      return;
    } catch {
      await wait(100);
    } finally {
      socket.destroy();
    }
  }
  throw Error("listener startup timeout");
}

function get(port, endpoint) {
  return new Promise((resolve, reject) => {
    const agent = endpoint.startsWith("http://") ? false : undefined;
    const req = http.get({host, port, path: endpoint, agent}, res => {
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

function cpuMs(pid) {
  if (process.platform !== "darwin") return null;
  const time = execFileSync("ps", ["-p", String(pid), "-o", "time="], {encoding: "utf8"});
  return Math.round(time.trim().split(":").reduce((n, value) => n * 60 + Number(value), 0) * 1000);
}

function stats(values) {
  values.sort((a, b) => a - b);
  const at = p => Number(values[Math.ceil(values.length * p) - 1]?.toFixed(2));
  return {n: values.length, median: at(.5), p95: at(.95), max: at(1)};
}

async function groupLoad(proc, api, mixed, target, url, label, peak) {
  const stream = net.connect(mixed, host);
  const read = async () => {
    const [chunk] = await once(stream, "data", {signal: AbortSignal.timeout(5000)});
    return chunk;
  };
  const address = host + ":" + target;
  try {
    await once(stream, "connect");
    stream.write(`CONNECT ${address} HTTP/1.1\r\nHost: ${address}\r\n\r\n`);
    let head = "";
    while (!head.includes("\r\n\r\n")) head += await read();
    if (!head.startsWith("HTTP/1.1 200")) throw Error("CONNECT failed");
    async function exchange() {
      stream.write(`GET /ordinary HTTP/1.1\r\nHost: ${address}\r\n\r\n`);
      let data = "";
      while (!data.endsWith('"ok"')) data += await read();
      if (!data.startsWith("HTTP/1.1 200")) throw Error("tunnel response");
    }
    await exchange();
    for (const size of [0, 127, 457]) {
      const fresh = [], live = [], pending = [];
      let errors = 0, busy = false;
      peak(true);
      const sample = () => {
        const t = performance.now();
        pending.push(get(mixed, `http://${address}/ordinary`).then(value => {
          if (value !== "ok") throw Error("unexpected body");
          fresh.push(performance.now() - t);
        }).catch(() => errors++));
        if (!busy) {
          busy = true;
          pending.push(exchange().then(() => live.push(performance.now() - t))
            .catch(() => errors++).finally(() => busy = false));
        }
      };
      const cpu = cpuMs(proc.pid);
      const start = performance.now();
      const timer = setInterval(sample, 30);
      let result;
      try {
        sample();
        result = size ? await get(api, `/group/g${size}/delay?url=${url}&timeout=3000`) : await wait(900);
      } finally {
        clearInterval(timer);
      }
      const elapsed = Math.round(performance.now() - start);
      const cpuTime = cpuMs(proc.pid);
      await Promise.all(pending);
      const ok = size ? names.slice(0, size).filter(n => Number.isFinite(result[n])).length : 0;
      console.log(JSON.stringify({label, size, ok, elapsed, peak: peak(false),
        cpuMs: cpu === null ? null : cpuTime - cpu, errors, fresh: stats(fresh), live: stats(live)}));
      if (errors || !fresh.length || !live.length) process.exitCode = 1;
      await wait(600);
    }
  } finally {
    stream.destroy();
  }
}

// Two concurrent group requests must leave room for an independent probe.
// Use stalled loopback HTTP proxies to keep the shared semaphore occupied.
async function overlap(dir, label, binary, targetPort) {
  const sockets = new Set();
  const stall = net.createServer(socket => {
    sockets.add(socket);
    socket.on("error", () => {});
    socket.on("close", () => sockets.delete(socket));
    socket.resume();
  });
  const slowPort = await listen(stall);
  try {
    const port = await freePort();
    const nodes = names.slice(0, 300);
    const proxies = nodes.map(name =>
      "  - " + JSON.stringify({name, type: "http", server: host, port: slowPort}));
    const config = `external-controller: ${host}:${port}
proxies:
${proxies.join("\n")}
proxy-groups:
  - {name: slow, type: select, proxies: ${JSON.stringify(nodes)}}
`;
    await withCore(binary, path.join(dir, label + "-overlap"), config, port, async () => {
      const url = encodeURIComponent(`http://${host}:${targetPort}/ordinary`);
      const batch = () => get(port, `/group/slow/delay?url=${url}&timeout=2000`);
      const single = () => get(port, `/proxies/DIRECT/delay?url=${url}&timeout=100`);
      if (!(await single()).delay) throw Error("warm-up probe failed");
      const groups = Promise.all([batch(), batch()]);
      await wait(400);
      const active = sockets.size;
      const start = performance.now();
      const result = await single();
      const elapsed = Math.round(performance.now() - start);
      await groups;
      console.log(JSON.stringify({label, active, singleMs: elapsed, success: !!result.delay}));
      if (!active || !result.delay || elapsed > 200 || !(await single()).delay) process.exitCode = 1;
    });
  } finally {
    for (const socket of sockets) socket.destroy();
    stall.close();
  }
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
  const target = http.createServer(async (req, res) => {
    if (req.url === "/ordinary") {
      res.writeHead(200, {"Content-Length": 4}).end('"ok"');
      return;
    }
    peak = Math.max(peak, ++active);
    res.once("close", () => active--);
    await wait(lag);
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
    await withCore(mihomo, path.join(dir, "server"), listener, proxyPort, async () => {
      const clients = groupMode ? binaries.slice(1).map((bin, i) => ["client" + i, bin])
                                : Object.entries({mihomo, meowz});
      for (const [label, binary] of clients) {
        const port = await freePort();
        const config = `external-controller: ${host}:${port}\nproxies:\n${proxies}\n`;
        if (groupMode) {
          const mixed = await freePort();
          const groups = [127, 457].map(size =>
            "  - " + JSON.stringify({name: "g" + size, type: "select", proxies: names.slice(0, size)}));
          const profile = config + `mixed-port: ${mixed}\nproxy-groups:\n${groups.join("\n")}\n`;
          lag = 450;
          await withCore(binary, path.join(dir, label), profile, port, proc =>
            groupLoad(proc, port, mixed, targetPort, url, label, reset => {
              if (reset) peak = 0;
              return peak;
            }));
          await overlap(dir, label, binary, targetPort);
          continue;
        }
        await withCore(binary, path.join(dir, label), config, port, async () => {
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

const groupMode = process.argv[2] === "--group";
const binaries = process.argv.slice(groupMode ? 3 : 2).map(bin => path.resolve(bin));
if (groupMode ? binaries.length < 2 : binaries.length !== 2) throw Error("Expected paths to mihomo and meowz");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "probe-"));
benchmark(tmp, ...binaries)
  .finally(() => fs.rmSync(tmp, {recursive: true, force: true, maxRetries: 3}));
