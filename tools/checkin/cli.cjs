"use strict";

function taskCatalog(load) {
    const { TASK_CATALOG } = load("src/tasks/catalog");
    const { TASK_ENTRIES } = load("src/tasks/registry");
    if (!TASK_CATALOG.length || TASK_ENTRIES.length !== TASK_CATALOG.length) {
        throw new Error("checkin 任务目录与注册表不一致或为空");
    }
    const tasks = new Map(TASK_ENTRIES.map(({ id, task }) => [id, task]));
    for (const { id } of TASK_CATALOG) {
        const task = tasks.get(id);
        if (typeof task?.enabled !== "function" || typeof task?.run !== "function") {
            throw new Error(`checkin 任务没有可调用的实现 ${id}`);
        }
        tasks.delete(id);
    }
    return TASK_CATALOG;
}

module.exports = async function cli(command, options, load) {
    const catalog = taskCatalog(load);
    if (command === "tasks") {
        if (options.json) {
            console.log(JSON.stringify(catalog, null, 2));
        } else {
            for (const { id, label, description, configFlag } of catalog) {
                console.log(`${id.padEnd(18)} ${label}（${configFlag}）  ${description}`);
            }
        }
        return 0;
    }

    // checkin 会把前两个位置参数当作账号和密码。
    process.argv = process.argv.slice(0, 2);
    if (options.config !== undefined) process.env.CHECKIN_CONFIG = options.config;
    if (options.result !== undefined) process.env.CHECKIN_RESULT_JSON = options.result;
    const dryRun = options["dry-run"] || process.env.CHECKIN_DRY_RUN === "1";
    return load("index").main({
        dryRun,
        notify: dryRun || options["no-notify"] ? false : undefined,
        reportPath: options.report,
        // 保留空项交给原版校验，显式空列表不能退回全部任务。
        onlyTasks: options.tasks?.split(/[,\s]+/),
    });
};
