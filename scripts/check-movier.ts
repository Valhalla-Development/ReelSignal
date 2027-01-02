// Run inside a disposable API archive with a private mongod as documented.
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { file, serve, sleep, spawn } from "bun";
import { mongo } from "mongoose";

const [, , mode, executable, display] = process.argv;
if (!["fixture", "imdb", "empty", "live"].includes(mode)) {
    throw new Error("Choose fixture, empty, imdb or live");
}
if (!(executable?.startsWith("/") && (await file(executable).exists()))) {
    throw new Error("Absolute candidate path required");
}
const preview = display === "--preview";
if (preview && mode !== "fixture") {
    throw new Error("Use the isolated provider fixture for panel previews");
}
const port = process.env.TEST_MONGO_PORT;
if (!(port && /^[1-9]\d{0,4}$/.test(port)) || Number(port) > 65_535) {
    throw new Error("Provide a disposable loopback Mongo port");
}
const host = "127.0.0.1";
const database = `rs_test_${randomUUID()}`;
const uri = `mongodb://${host}:${port}/${database}?directConnection=true`;
const mock = mode === "fixture" || mode === "empty";
const tmdb = mode === "live" ? process.env.TMDB_API_KEY : undefined;
const read = mode === "live" ? process.env.TMDB_READ_ACCESS_TOKEN : undefined;
if (mode === "live" && !(tmdb || read)) {
    throw new Error("Live mode needs a caller credential");
}
const probe = serve({ fetch: () => new Response(), hostname: host, port: 0 });
const number = String(probe.port);
await probe.stop(true);
const base = `http://${host}:${number}`;
const api = spawn(
    [
        process.execPath,
        "--no-env-file",
        ...(mock ? ["--preload", "./scripts/reelsignal-provider.ts"] : []),
        "src/app.ts",
    ],
    {
        env: {
            Host: host,
            MongoUri: uri,
            NODE_ENV: "production",
            Port: number,
            ProxyHops: "0",
        },
        stderr: "pipe",
        stdout: "pipe",
        timeout: 150_000,
    }
);
const log = Promise.all([new Response(api.stdout).text(), new Response(api.stderr).text()]);
const deadline = Date.now() + 10_000;
function ready() {
    return fetch(`${base}/health`, { redirect: "error", signal: AbortSignal.timeout(900) })
        .then((r) => r.ok)
        .catch(() => false);
}
// biome-ignore lint/performance/noAwaitInLoops: Only one health probe may run at a time.
while (!(await ready())) {
    if (api.exitCode !== null || Date.now() > deadline) {
        throw new Error("Loopback API startup failed");
    }
    await sleep(90);
}
await using client = new mongo.MongoClient(uri, { serverSelectionTimeoutMS: 3000 });
// Only the disposable database recognizes this test value.
const key = `rsapp_${randomBytes(32).toString("base64url")}`;
const digest = `sha256:${createHash("sha256").update(key).digest("hex")}`;
const keys = client.db().collection("apiKeys");
await keys.insertOne({ appId: "reelsignal-app", key: digest });
const command = preview
    ? [executable, "--demo", "--show"]
    : [executable, "--ignored", "--exact", "metadata::tests::local_movier_contract", "--nocapture"];
const child = spawn(command, {
    env: {
        REELSIGNAL_CASE: mode,
        REELSIGNAL_MOVIER_ORIGIN: base,
        REELSIGNAL_TEST_API_KEY: key,
        REELSIGNAL_TEST_TMDB_KEY: mode === "live" ? (tmdb ?? read!) : mode === "fixture" ? "d".repeat(32) : "c".repeat(32),
        ...(preview && {
            HOME: process.env.HOME,
            PATH: process.env.PATH,
            TMPDIR: process.env.TMPDIR,
        }),
    },
    stderr: "pipe",
    stdin: "pipe",
    stdout: "pipe",
    timeout: preview ? 120_000 : 60_000,
});
const stderr = new Response(child.stderr).text();
try {
    let output = "";
    let revoked = false;
    for await (const chunk of child.stdout.pipeThrough(new TextDecoderStream())) {
        output += chunk;
        if (!(preview || revoked) && output.includes("fixture-revoke\n")) {
            const result = await keys.deleteOne({ appId: "reelsignal-app", key: digest });
            if (result.deletedCount !== 1) {
                throw new Error("Fixture revocation failed");
            }
            revoked = true;
            child.stdin.write("removed\n");
            await child.stdin.flush();
        }
    }
    const exit = await child.exited;
    const err = await stderr;
    if (
        exit !== 0 ||
        !(preview || (revoked && output.includes("1 passed"))) ||
        err.includes("panicked at") ||
        output.includes(key) ||
        err.includes(key)
    ) {
        throw new Error("Metadata contract failed");
    }
} finally {
    if (child.exitCode === null) {
        child.kill();
    }
    api.kill("SIGTERM");
    await api.exited;
}
const text = (await log).join("");
if (
    text.includes(key) ||
    /rsapp_|tt0816692|tmdbId=|imdbId=|private\.invalid|Personal fixture|X-TMDB-Credential|Authorization: Bearer|[a-f0-9]{64}|[ac]{32}|Bearer [b]{32}/i.test(
        text
    )
) {
    throw new Error("Private fields in captured API logs");
}
console.log(
    mode,
    "production API entry, scoped app authentication and revocation, metadata and redaction passed"
);
