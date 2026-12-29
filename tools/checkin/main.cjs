"use strict";

const fs = require("node:fs");
const net = require("node:net");
const { fork } = require("node:child_process");
const { createRequire } = require("node:module");
const { randomUUID } = require("node:crypto");
const { resolve, join } = require("node:path");
const { setTimeout: delay } = require("node:timers/promises");
const { parseArgs } = require("node:util");

const help = `DoctorateNext · cargo xtask checkin <命令> [--dir <checkin 根目录>]
  tasks [--json]                    显示原版任务目录、配置开关和执行顺序
  run [--tasks checkin,mail] [--dry-run] [--no-notify]
      [--config 路径] [--report 路径] [--result 路径]
                                    单次运行 CLI，默认按账号开关及编排执行
  web [--port 8787]                 前台运行原版 WebUI，Ctrl+C 结束
  start [--port 8787] [--json]      后台启动或连接已托管的 WebUI
  status [--json]                   查询本数据目录的托管状态
  stop [--json]                     关闭本数据目录的托管服务，会中断运行中的任务

需 Node.js 22+ 和已安装依赖的 checkin。目录依次取 --dir、DTNEXT_CHECKIN_DIR、../checkin。
优先运行源码及同版 Worker，只有发布包时使用 build。端口默认取 WEBUI_PORT 或 8787。
WebUI 仅监听 127.0.0.1，沿用 CHECKIN_DATA_DIR 或 checkin/data，启动即检查定时计划。
同一数据目录不要另开原版服务。账号、编排、实时模式、定时计划、报告和通知在 WebUI 管理。

单次 run 使用原版 CLI 的 CHECKIN_ACCOUNTS 或 CHECKIN_PHONE / CHECKIN_PASSWORD 环境变量，
不读取 WebUI 账号库。显式路径相对 DoctorateNext 根目录，默认配置和状态在 checkin 目录。
演练也会登录真实账号，正式运行可能消耗游戏资源。仅应使用已授权的账号。`;

function parse() {
    const [command, ...args] = process.argv.slice(2);
    if (!command || [command, ...args].some(arg => arg === "-h" || arg === "--help")) {
        console.log(help);
        return;
    }
    const string = { type: "string" };
    const flag = { type: "boolean" };
    const options = { dir: string };
    switch (command) {
        case "run":
            Object.assign(options, { tasks: string, config: string, report: string, result: string,
                "dry-run": flag, "no-notify": flag });
            break;
        case "web":
            options.port = string;
            break;
        case "start":
            options.port = string;
            options.json = flag;
            break;
        case "stop":
            options.instance = string;
            options.json = flag;
            break;
        case "status": case "tasks":
            options.json = flag;
            break;
        default:
            throw new Error("未知命令，请查看 cargo xtask checkin --help");
    }
    const { values } = parseArgs({ args, options });
    for (const key of ["config", "report", "result"]) {
        if (values[key] !== undefined) values[key] = resolve(values[key]);
    }
    return { command, values };
}

// 源码目录中可能仍有旧 build。服务端、批处理 Worker、任务目录和单次 CLI 必须使用同一份实现。
function modules(root, version) {
    const local = createRequire(join(root, "package.json"));
    const source = fs.existsSync(join(root, "webui/server.ts"));
    const entry = name => join(root, source ? "" : "build", name + (source ? ".ts" : ".js"));
    if (source) {
        process.env.TS_NODE_PROJECT = join(root, "tsconfig.json");
        process.env.TS_NODE_TRANSPILE_ONLY = "1";
        local("ts-node/register/transpile-only");
    }
    const load = name => local(entry(name));
    if (load("webui/lib/types").WEBUI_VERSION !== version) {
        throw new Error("checkin 的 WebUI 与 package.json 版本不同，请更新完整源码或重新构建");
    }
    process.env.CHECKIN_WORKER_ENTRY = local.resolve(entry("webui/worker"));
    return load;
}

function alive(pid) {
    try {
        process.kill(pid, 0);
        return true;
    } catch (error) {
        if (error.code === "ESRCH") return false;
        throw error;
    }
}

function readOwner(file) {
    let state;
    try {
        state = JSON.parse(fs.readFileSync(file, "utf8"));
    } catch (error) {
        if (error.code === "ENOENT") return null;
        throw error;
    }
    if (!Number.isSafeInteger(state.pid) || state.pid < 1 || !Number.isInteger(state.port)
        || state.port < 1 || state.port > 65535 || !/^[0-9a-f-]{36}$/.test(state.id)) {
        throw new Error("checkin 托管记录无效");
    }
    return state;
}

function ensurePort(port) {
    return new Promise((done, reject) => {
        const server = net.createServer();
        server.once("error", () => reject(new Error("checkin 端口 " + port + " 不可用，请先检查已有服务")));
        server.listen(port, "127.0.0.1", () => server.close(done));
    });
}

async function inspect(state) {
    const url = "http://127.0.0.1:" + state.port;
    const response = await fetch(url + "/api/status", { signal: AbortSignal.timeout(3000), redirect: "error" });
    const body = await response.json();
    if (!response.ok || body.version !== state.version || typeof body.setupRequired !== "boolean") {
        throw new Error("未能确认本机 checkin 服务版本和状态");
    }
    return { ...state, url, setupRequired: body.setupRequired };
}

async function serve(state, file) {
    const load = modules(state.root, state.version);
    if (!fs.existsSync("webui/public/index.html") || !fs.existsSync(join(process.env.CHECKIN_EXCEL_DIR || "excel", "stages.json"))) {
        throw new Error("checkin 缺少 WebUI 前端或 excel 游戏数据");
    }
    // 原版在 listen 之前便会清理中断的运行记录，必须先确认端口和数据目录未被占用。
    await ensurePort(state.port);
    const old = readOwner(file);
    if (old && !alive(old.pid)) fs.unlinkSync(file);
    fs.writeFileSync(file, JSON.stringify(state), { flag: "wx", mode: 0o600 });
    const stop = file + "." + state.id;
    process.once("exit", () => {
        fs.rmSync(stop, { force: true });
        if (readOwner(file)?.id === state.id) fs.unlinkSync(file);
    });
    Object.assign(process.env, {
        WEBUI_HOST: "127.0.0.1", WEBUI_PORT: String(state.port), WEBUI_TRUST_PROXY: "0",
        CHECKIN_DTNEXT_ENABLED: "0",
    });
    load("webui/server");
    // Windows 的直接进程终止不会调用 WebUI 的 SIGTERM 收尾逻辑。
    fs.watchFile(stop, { interval: 400, persistent: false }, stat => {
        if (stat.nlink) process.emit("SIGTERM");
    });
    if (process.send) {
        const status = await inspect(state);
        process.send({ status }, () => process.disconnect());
    }
}

function background(root, port) {
    return new Promise((done, reject) => {
        const child = fork(__filename, ["start", "--dir", root, "--port", String(port)], {
            detached: true, windowsHide: true, stdio: ["ignore", "ignore", "ignore", "ipc"],
        });
        const timeout = setTimeout(() => {
            reject(new Error("启动超时，请先查询 checkin status 确认服务状态"));
            child.disconnect();
        }, 30000);
        child.unref();
        child.once("error", reject);
        child.once("exit", () => {
            clearTimeout(timeout);
            reject(new Error("checkin 启动失败，请用 cargo xtask checkin web 查看启动信息"));
        });
        child.once("message", message => {
            clearTimeout(timeout);
            if (message.error) reject(new Error(message.error));
            else done(message.status);
        });
    });
}

async function manage(command, root, port, version, instance) {
    const dir = resolve(process.env.CHECKIN_DATA_DIR || "data", "runtime");
    const file = join(dir, "dtnext.json");
    const owner = readOwner(file);
    if (owner && alive(owner.pid)) {
        if (owner.root !== root) throw new Error("该数据目录已由另一份 checkin 托管");
        if (command === "web") throw new Error("checkin 已在运行，请使用 status 查看");
        if (command !== "stop") return inspect(owner);
        if (instance && instance !== owner.id) throw new Error("checkin 实例已更换，请刷新状态");
        fs.writeFileSync(file + "." + owner.id, "", { mode: 0o600 });
        for (let i = 0; i < 90; i++) {
            await delay(100);
            if (!alive(owner.pid) || readOwner(file)?.id !== owner.id) break;
        }
        if (readOwner(file)?.id === owner.id && alive(owner.pid)) throw new Error("等待 checkin 停止超时");
    }
    if (command === "status" || command === "stop") return { root, port, version, pid: 0 };
    if (command === "start" && !process.send) return background(root, port);
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
    await serve({ root, port, version, pid: process.pid, id: randomUUID() }, file);
}

async function main() {
    const args = parse();
    if (!args) return;
    const { command, values } = args;
    const path = resolve(values.dir || process.env.DTNEXT_CHECKIN_DIR || "../checkin");
    if (!fs.existsSync(join(path, "package.json"))) throw new Error("请选择 checkin 根目录或指定 --dir，当前目录为 " + path);
    const root = fs.realpathSync.native(path);
    process.chdir(root);
    const { name, version } = JSON.parse(fs.readFileSync("package.json", "utf8"));
    if (name !== "ark_auto" || !version) throw new Error("所选目录不是 checkin 项目");
    if (command === "tasks" || command === "run") {
        process.exitCode = await require("./cli.cjs")(command, values, modules(root, version));
        return;
    }
    const port = Number(values.port ?? process.env.WEBUI_PORT ?? 8787);
    if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("checkin 端口须在 1–65535 之间");
    const status = await manage(command, root, port, version, values.instance);
    if (!status) return;
    if (values.json) console.log(JSON.stringify(status));
    else console.log("checkin " + status.version + " · " + (status.pid ? status.url + "  PID " + status.pid : "未运行") + "\n" + status.root);
}

main().catch(error => {
    const message = error.code === "MODULE_NOT_FOUND"
        ? "checkin 缺少模块，请在其根目录安装依赖（npm ci）。" + error.message.split("\n")[0]
        : error.message;
    if (process.send) process.send({ error: message }, () => process.exit(1));
    else {
        console.error(message);
        process.exitCode = 1;
    }
});
