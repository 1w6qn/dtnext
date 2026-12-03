"""Translate the solver's game-time actions to a standard MAA Copilot operation."""

from collections import Counter, defaultdict


DIRECTIONS = {"up": "Up", "right": "Right", "down": "Down", "left": "Left"}
DEPLOY_ACTIONS = {"deploy", "tokenDeploy", "stageDeploy"}
STAGE_CARD_NAMES = {"trap_049_candle": "骑士之徽", "trap_012_mine": "干扰地雷",
                    "trap_006_antidr": "干扰装置", "trap_087_allady": "阿勒黛的卫护"}
ROLES = {"CASTER", "MEDIC", "PIONEER", "SNIPER", "SPECIAL", "SUPPORT", "TANK", "WARRIOR"}


def automatic_retreat_notice(solution):
    count = (solution.get("native") or {}).get("nativeSideEffects", 0)
    if type(count) is not int or count < 0:
        raise ValueError("原生复放的召唤物自动腾格次数无效")
    if count:
        return f"原生引擎自动为部署腾格 {count} 次，玩家操作记录缺少对应的召唤物主动撤退步骤。"
    return ""


def require_maa_retreats(solution):
    notice = automatic_retreat_notice(solution)
    if notice:
        raise ValueError(f"{notice}请用 --verify-with 重新求解并验证后导出 MAA，"
                         "或用 --format text,battleReplay 导出本次原生复放记录。")


def character_info(names, char_id, fallback=None):
    entry = names.get(char_id)
    if isinstance(entry, dict):
        name = entry.get("name") or fallback
        role = entry.get("profession")
    else:
        name, role = entry or fallback, None
    if not isinstance(name, str) or not name.strip() or name == char_id:
        raise ValueError(f"缺少 {char_id} 在 MAA 中使用的卡牌名称")
    return name, role.lower() if role in ROLES else None


def location(action, height):
    row, col = action.get("row"), action.get("col")
    if type(row) is not int or type(col) is not int or not (0 <= row < height and 0 <= col <= 255):
        raise ValueError(f"部署或操作的地图坐标无效：row={row}, col={col}, height={height}")
    return [col, height - 1 - row]


def render_maa(solution, actions, names, map_height):
    """Use the selected form's character-table row and the resolved timeline in file order."""
    require_maa_retreats(solution)
    if type(map_height) is not int or not 1 <= map_height <= 256:
        raise ValueError("MAA 导出需要关卡的实际地图高度")
    stage_id = solution.get("stageId")
    if not isinstance(stage_id, str) or not stage_id:
        raise ValueError("MAA 导出需要唯一的 stageId")

    roles_by_name = defaultdict(set)
    for row in names.values():
        if isinstance(row, dict) and row.get("name") and row.get("profession") in ROLES:
            roles_by_name[row["name"]].add(row["profession"])

    members = {}
    for member in solution["squad"]:
        char_id = member["charId"]
        if char_id in members:
            raise ValueError(f"编队中重复出现 {char_id}")
        form = member.get("tmplId")
        name, role = character_info(names, form or char_id, member.get("name"))
        skill = member.get("skillIndex")
        if skill is not None and (type(skill) is not int or not -1 <= skill <= 2):
            raise ValueError(f"{name} 的技能槽 {skill} 无法转换为 MAA 技能序号")
        if skill in (None, -1) and member.get("skillId"):
            raise ValueError(f"{name} 的技能 {member['skillId']} 缺少技能槽")
        oper = {"name": name, "skill": 0 if skill is None else skill + 1, "skill_usage": 0}
        if form or member.get("hasAlternateForms") or len(roles_by_name[name]) > 1:
            if not role:
                raise ValueError(f"需要 {form or char_id} 的角色表职业以指定 {name} 的形态")
            oper["role"] = role
        requirements = {dst: member[src] for src, dst in (("phase", "elite"), ("level", "level"))
                        if member.get(src) is not None}
        if requirements:
            oper["requirements"] = requirements
        members[char_id] = oper

    counts = Counter(oper["name"] for oper in members.values())
    groups, opers, targets = [], [], {}
    group_selectors = set()
    for char_id, oper in members.items():
        name = oper["name"]
        if counts[name] == 1:
            opers.append(oper)
            targets[char_id] = name
        else:
            role = oper.get("role")
            if not role or (name, role) in group_selectors:
                raise ValueError(f"MAA 无法用名称和职业区分编队中的多个{name}")
            group_selectors.add((name, role))
            alias = f"{name} ({role})"
            groups.append({"name": alias, "opers": [oper]})
            targets[char_id] = alias

    steps = [{"type": "ResetStopwatch"}]
    card_sources = {}
    previous = 0
    for action in actions:
        at = action.get("at")
        if type(at) not in (int, float) or not previous <= at <= 2147483.647:
            raise ValueError(f"MAA 操作时间无效或顺序颠倒：{at}")
        previous = at
        char_id, kind = action["charId"], action["type"]
        target = targets.get(char_id)
        step = {"elapsed_time": round(at * 1000)}
        if kind in DEPLOY_ACTIONS:
            if kind != "deploy":
                if kind == "tokenDeploy":
                    owner = action.get("ownerCharId")
                    if owner not in members or char_id in members:
                        raise ValueError(f"召唤物 {char_id} 缺少可核实的编队持有者")
                    source = kind, char_id, owner
                else:
                    source = kind, char_id, action["uniqueId"]
                name = action.get("name") or STAGE_CARD_NAMES.get(char_id)
                target, _ = character_info(names, char_id, name)
                if target in counts or target in targets.values() or card_sources.setdefault(target, source) != source:
                    raise ValueError(f"MAA 无法按卡牌名称区分多个{target}")
            elif target is None:
                raise ValueError(f"部署引用了编队以外的干员 {char_id}")
            direction = DIRECTIONS.get(action.get("direction"))
            if direction is None:
                raise ValueError(f"{char_id} 缺少可转换的部署朝向")
            step.update(type="Deploy", name=target, location=location(action, map_height), direction=direction)
        elif kind == "tokenRetreat":
            if action.get("ownerCharId") not in members or char_id in members:
                raise ValueError(f"撤退的召唤物 {char_id} 缺少可核实的编队持有者")
            step.update(type="Retreat", location=location(action, map_height))
        elif kind in ("skill", "retreat"):
            step["type"] = "Skill" if kind == "skill" else "Retreat"
            if target is not None:
                step["name"] = target
            elif any(source[:2] == ("tokenDeploy", char_id) for source in card_sources.values()):
                # Multiple instances share the summon card's OCR name.
                step["location"] = location(action, map_height)
            else:
                raise ValueError(f"{kind} 引用了编队和召唤物之外的单位 {char_id}")
        else:
            raise ValueError(f"不支持导出 MAA 动作 {kind!r}")
        steps.append(step)
    steps.append({"type": "SkillDaemon"})

    code = solution.get("code") or stage_id
    title = " ".join(filter(None, (code, solution.get("stageName"))))
    details = [
        "从开局保持一倍速。MAA 识别初始卡组后开始计时，按墙钟毫秒依次执行。",
        "开局识别、暂停、设备性能和连续操作会影响游戏内落点。请使用求解时的技能练度、潜能、信赖和模组。",
    ]
    for member in solution["squad"]:
        loadout = []
        if member.get("skillLevel"):
            loadout.append(f"技能等级 {member['skillLevel']}")
        if member.get("potentialRank") is not None:
            loadout.append(f"潜能 {member['potentialRank'] + 1}")
        if member.get("favorPercent") is not None:
            loadout.append(f"信赖 {member['favorPercent']}%")
        module = member.get("uniequipId")
        if module:
            loadout.append(f"模组 {module} 等级 {member['uniequipLevel']}")
        elif "uniequipId" in member:
            loadout.append("无模组")
        if loadout:
            details.append(targets[member["charId"]] + "　" + "，".join(loadout))
    result = {
        "stage_name": stage_id,
        "minimum_required": "v6.17.0" if any("role" in oper for oper in members.values()) else "v5.27.0",
        "doc": {"title": title, "details": "\n".join(details)},
        "opers": opers,
        "actions": steps,
    }
    if stage_id.endswith("#f#"):
        result["difficulty"] = 2
    if groups:
        result["groups"] = groups
    return result
