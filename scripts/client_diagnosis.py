"""Explain a failed client run from its recorded observations."""


_ACTIONS = ("ui_click", "ui_set_text", "ui_scroll", "battle")
_PHASES = {
    "local": ("local_connection", "本地客户端连接失败", "核对实例的管道、游戏端口和本地服务状态。"),
    "home": ("navigation_failed", "未能返回起始界面", "核对前景弹窗和返回路线。"),
    "save": ("start_save", "保存起点失败", "核对起点名称、路径和选取的分区字段。"),
    "restore": ("start_restore", "恢复起点失败", "核对账号、内容包及各分区的提交回执。"),
    "mail": ("mail_setup", "测试邮件准备失败", "核对收件箱中的待领邮件与本轮草稿。"),
    "sync": ("client_sync", "客户端未完成起点同步", "核对同步回执和客户端字段差异。"),
    "before": ("before_state", "初始状态检查失败", "核对测试起点、同组前序操作和字段期望。"),
    "after": ("after_state", "结束状态检查失败", "比对响应中的增量、分区回读和客户端字段。"),
    "delta": ("delta_state", "状态增量检查失败", "核对操作前后的字段、奖励数量及额外请求。"),
    "capture": ("capture_failed", "服务端抓包失败", "核对管理面连接、抓包容量和游标。"),
}


def _finding(phase, error, step, received):
    if error == "恢复后字段与起点不一致":
        return "restore_mismatch", "恢复后回读与起点不一致", "比对已提交分区和回读差异，检查是否有并发写入。"
    if error.startswith("检测到额外请求 ") or "出现多次，停止操作" in error:
        return "request_duplicate", "出现重复请求", "按抓包序号核对触发次数和每次请求的结果。"
    if error.startswith("未观察到 "):
        if received:
            return "request_late", "超时后的补采发现目标请求", "核对请求时序及补采到的请求内容。"
        return "request_missing", "等待期内未观察到目标请求", "核对最后一次操作的目标、前景界面和抓包范围。"
    if error == "未开启服务端抓包" or error.startswith("capture"):
        return _PHASES["capture"]
    if "客户端桥" in error or "桥请求失败" in error:
        return "bridge_failed", "客户端桥通信失败", "核对实例管道和桥任务的完成状态。"
    if "尚未连接指定的本地服务" in error:
        return _PHASES["local"]
    if step.get("op") == "battle":
        stage = step["battle"]["phase"]
        advice = {
            "prepare": "检查任务起点、录像和客户端作战状态。",
            "import": "核对作业格式、关卡和干员名称。",
            "settlement": "核对开战、结算、录像回执与理智、库存、任务增量。",
        }.get(stage, "根据最后的作业动作、编队和原生提示定位阻塞。")
        return f"battle_{stage}", f"战斗在 {stage} 阶段失败", advice
    if step.get("op") == "request" or error.startswith("/account/syncStatus "):
        if " HTTP " in error:
            return "request_http", "端点 HTTP 状态异常", "按抓包序号和处理器检查服务端错误。"
        if " result=" in error:
            return "request_result", "端点返回业务错误", "核对请求参数、业务前置条件和返回码。"
        if "被截断" in error:
            return "capture_truncated", "抓包内容被截断", "检查抓包大小限制，不能据此判断字段缺失。"
        if error.startswith("请求 "):
            return "request_body", "请求字段不符", "比对实际请求、计划中的 body 和请求契约。"
        if error.startswith("响应 ") or error.endswith(" 为空"):
            return "response_body", "响应字段不符", "比对实际响应、计划中的字段和响应契约。"
        return "request_check", "请求核对失败", "按抓包序号核对请求和响应的字段路径及类型。"
    if error.startswith("当前界面未匹配"):
        return "scene_unknown", "未识别当前界面", "核对前景弹窗和场景识别条件。"
    if error.startswith(("未到达 ", "恢复后前景与 ")):
        return "scene_mismatch", "前景界面与预期不符", "核对当前弹窗、目标场景和已执行的导航路线。"
    if error.startswith("恢复路线不能重复点击"):
        return "repeated_click", "恢复路线包含重复点击", "检查恢复路线与已执行步骤中的重复控件。"
    if error.startswith("没有可达的导航路线"):
        return "route_missing", "目标场景不可达", "核对当前位置到目标场景的有向路线。"
    if (error.startswith("无法判定场景") or "UI selector" in error or "UI scan" in error
            or any(c.get("reason") in ("ambiguous_selector", "scan_truncated") for c in step.get("failed", []))):
        return "ui_selector", "无法唯一定位控件", "收窄扫描根节点，核对路径和匹配数量。"
    if "failed" in step:
        return "ui_condition", "界面条件未满足", "核对控件实际状态、前景界面和稳定等待时间。"
    if step.get("attempted") is False:
        return "ui_precheck", "控件操作前检查失败", "核对客户端连接和控件路径。"
    if step.get("op") in _ACTIONS:
        return "ui_action", "控件操作失败", "核对控件路径、激活状态和父级交互限制。"
    return _PHASES.get(phase, ("execution_failed", "执行失败", "结合错误信息检查失败阶段的配置和连接。"))


def _diff(expected, actual):
    return {k: {"expected": v, "actual": actual[k]} for k, v in expected.items()
            if k in actual and (type(actual[k]) is not type(v) or actual[k] != v)}


def diagnose(entry, case=None, *, phase=None, routes=None):
    error = entry["error"]
    phase = phase or entry.get("phase") or ("restore" if "start" in entry else "steps")
    steps, rows = entry.get("steps", []), entry.get("requests", [])
    navigation = entry.get("navigation", [])
    nav = navigation[-1] if navigation and "error" in navigation[-1] else None
    step = steps[-1] if steps and phase in ("home", "steps") else {}
    if nav and "error" not in step:
        step = {}
    endpoint = step.get("path") if step.get("op") == "request" else None
    if error.startswith("检测到额外请求 "):
        endpoint = error.split()[-1]
    elif phase == "sync":
        endpoint = "/account/syncStatus"
    received = any(r["path"] == endpoint and not r.get("checked") for r in rows)
    code, summary, advice = _finding(phase, error, step, received)
    facts = {key: entry[key] for key in ("error", "scene", "uiScene", "sceneError", "uiSceneError",
                                        "captureError", "observationError", "start", "mailId") if key in entry}
    result = {"phase": phase, "code": code, "summary": summary, "facts": facts}
    if nav:
        facts["navigation"] = nav
        result.update(op="goto", target=nav["target"])
    if step:
        result.update(step=len(steps), op=step["op"])
        for key in ("matches", "matchCount"):
            if key in step:
                facts[key] = step[key]
        if step.get("failed"):
            facts["failed"] = step["failed"]
            selector = step["failed"][0]["selector"]
            if "path" in selector:
                result["path"] = selector["path"]
        elif "checks" in step:
            facts["checks"] = step["checks"]
        if "path" in step:
            result["path"] = step["path"]
    if endpoint:
        result["endpoint"] = endpoint
        contract = (routes or {}).get(endpoint)
        if contract:
            result["contract"] = {k: contract[k] for k in ("handler", "request", "response") if k in contract}
        if code in ("request_body", "response_body") and case:
            key = "body" if code == "request_body" else "response"
            specs = [s["request"] for s in case["steps"] if s.get("request", {}).get("path") == endpoint]
            matches = [r for r in rows if r["path"] == endpoint]
            for spec, row in zip(specs, matches):
                if not row.get("checked") and key in row:
                    facts["diff"] = _diff(spec.get(key, {}), row[key])
                    break
    if rows:
        facts["requests"] = []
        for row in rows:
            item = {k: row[k] for k in ("seq", "path", "status", "checked") if k in row}
            if row.get("checked") and (contract := (routes or {}).get(row["path"])):
                item["handler"] = contract.get("handler")
            facts["requests"].append(item)
    key = "client" if phase == "sync" else phase
    if key in ("before", "after", "delta", "client") and key in entry:
        facts["diff"] = _diff((case or {}).get(key, {}), entry[key])
    if "observed" in entry:
        before, observed = entry.get("before", {}), entry["observed"]
        facts["sampledFields"] = len(before.keys() & observed.keys())
        facts["changedFields"] = list(_diff(before, observed))
    # 抽查字段未变或未抓到请求，都不能证明点击没有触发写入。
    if phase == "restore":
        uncertain = bool(entry.get("start", {}).get("changed"))
    elif phase == "mail":
        uncertain = error != "有其他待领邮件，无法隔离本轮收取结果"
    else:
        action = next((s for s in reversed(steps) if s["op"] in _ACTIONS and s.get("attempted", True)), None)
        if action:
            facts["lastAction"] = action
        uncertain = phase in ("steps", "home", "after", "delta", "capture") and bool(action or endpoint)
    result["writeUncertain"] = uncertain
    result["next"] = advice + ("先核对服务端状态和回执，勿重复写入。" if uncertain else "")
    return result
