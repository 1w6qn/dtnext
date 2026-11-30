"""Deterministic, intentionally limited Regulation basic combat simulator."""
from collections import Counter
from dataclasses import dataclass
import hashlib
import json
import math

TICK = 0.1
BACKEND = "basic-combat-v1"
ATTESTED = {
    "activity_table.json": "8a4327bb9651f875c67990e3a2faab2ba8fe81559d322cdbd27bf34bf0f7169d",
    "character_table.json": "eb6fff6fb3ce605bd60db2206a644625a3d145b4c46fa126f218cd51df4f1f1d",
    "range_table.json": "26839875de296c42e066aa9d3f511dfee648c86442e5a0ba4537b58b737b96e1",
    "enemy_database.json": "7bc8db35c0e13105b10278017df07ae8be1cfba1ae8af8b44cf5d23fffe3577d",
}
GROUND = frozenset(("protector", "pioneer", "charger", "fighter", "artsfghter", "lord"))
FACING = ("right", "up", "left", "down")


def verified_inputs(directory):
    table = {}
    for name, expected in ATTESTED.items():
        raw = (directory / name).read_bytes()
        if hashlib.sha256(raw).hexdigest() != expected:
            raise ValueError(f"unexpected source hash: {name}")
        table[name] = json.loads(raw)
    return table


@dataclass(frozen=True)
class Stats:
    hp: float
    atk: float
    defense: float
    resistance: float
    interval: float

    @classmethod
    def from_fields(cls, get):
        fields = list(map(get, ("maxHp", "atk", "def", "magicResistance", "baseAttackTime", "attackSpeed")))
        if not all(type(n) in (float, int) and math.isfinite(n) and n >= 0 for n in fields):
            raise ValueError("invalid battle attributes")
        hp, attack, defense, resistance, base, speed = fields
        if hp <= 0 or base <= 0 or speed <= 0:
            raise ValueError("invalid health or attack interval")
        return cls(hp, attack, defense, resistance, base * 100 / speed)


@dataclass(frozen=True)
class Form:
    stats: Stats
    block: int
    kind: str
    offsets: tuple


class Catalogue:
    def __init__(self, tables):
        self.season = tables["activity_table.json"]["activity"]["AUTOCHESS"]["act3autochess"]["V3_1"]
        self.characters = tables["character_table.json"]
        self.ranges = tables["range_table.json"]
        self.enemies = {row["Key"]: row["Value"] for row in tables["enemy_database.json"]["enemies"]}
        self.forms = {}

    def form(self, chess):
        if chess not in self.forms:
            self.forms[chess] = self.build_form(chess)
        return self.forms[chess]

    def build_form(self, chess):
        season = self.season
        normal = season["chessNormalIdLookupDict"].get(chess, chess)
        shop = season["charShopChessDatas"].get(normal, {})
        row = self.characters.get(shop.get("charId"), {})
        kind = row.get("subProfessionId")
        if kind not in GROUND or shop.get("tmplId"):
            return None
        status = season["charChessDataDict"][chess]["status"]
        phase = row["phases"][int(status["evolvePhase"].split("_")[1])]
        lo, hi = phase["attributesKeyFrames"]
        level = status["charLevel"]
        if not lo["level"] <= level <= hi["level"]:
            raise ValueError(f"invalid character level: {chess}")
        alpha = (level - lo["level"]) / max(1, hi["level"] - lo["level"])
        def attr(key):
            low, high = lo["data"][key], hi["data"][key]
            value = low + (high - low) * alpha
            return math.floor(value + 0.5) if key in ("maxHp", "atk", "def", "blockCnt") else value
        grids = self.ranges[phase["rangeId"]]["grids"]
        return Form(Stats.from_fields(attr), attr("blockCnt"), kind,
                    tuple((grid["col"], grid["row"]) for grid in grids))

    def enemy(self, key, level):
        attributes = {}
        layers = sorted(self.enemies[key], key=lambda item: item["level"])
        if not any(row["level"] == level for row in layers):
            raise ValueError(f"unknown enemy level: {key}/{level}")
        for layer in layers:
            if layer["level"] <= level:
                for name, value in layer["enemyData"]["attributes"].items():
                    if value["m_defined"]:
                        attributes[name] = value["m_value"]
        stats = Stats.from_fields(attributes.__getitem__)
        speed = attributes["moveSpeed"]
        if not math.isfinite(speed) or speed <= 0:
            raise ValueError(f"invalid enemy speed: {key}")
        return stats, speed


def point(position):
    return position["col"], position["row"]


@dataclass(frozen=True)
class Route:
    points: tuple
    distances: tuple

    @classmethod
    def parse(cls, row):
        if row["motionMode"] not in ("WALK", "FLY") or any(
                any(row[key].values()) for key in ("spawnRandomRange", "spawnOffset")):
            raise ValueError("unsupported route motion or offset")
        checkpoints = row["checkpoints"]
        if any(node["type"] != "MOVE" or node["time"] != 0 for node in checkpoints):
            raise ValueError("unsupported non-move checkpoint")
        points = (point(row["startPosition"]), *(point(node["position"]) for node in checkpoints),
                  point(row["endPosition"]))
        distances = [0.0]
        for start, end in zip(points, points[1:]):
            if start == end or (start[0] != end[0] and start[1] != end[1]):
                raise ValueError("backend only supports nonzero axis-aligned segments")
            distances.append(distances[-1] + math.dist(start, end))
        return cls(points, tuple(distances))

    def cell(self, distance):
        for i, after in enumerate(self.distances[1:]):
            if distance <= after:
                start, end = self.points[i:i + 2]
                t = (distance - self.distances[i]) / (after - self.distances[i])
                return tuple(math.floor(a + (b - a) * t + 0.5) for a, b in zip(start, end))
        return self.points[-1]

    def cells(self):
        return {self.cell(distance) for distance in range(int(self.distances[-1]) + 1)}

    def block_points(self, blockers):
        return [(float(d), blockers[cell]) for d in range(1, int(self.distances[-1]))
                if (cell := self.cell(d)) in blockers]


@dataclass
class Defender:
    instance: int
    chess: str
    cell: tuple
    facing: int
    coverage: frozenset
    form: Form
    hp: float
    ready: int = 0


@dataclass
class Enemy:
    instance: int
    flight: bool
    route: Route
    speed: float
    stats: Stats
    hp: float
    stops: tuple
    distance: float = 0.0
    target: int | None = None
    ready: int = 0


def attack_area(form, cell, facing):
    x, y = cell
    turns = lambda dx, dy: ((dx, dy), (-dy, dx), (-dx, -dy), (dy, -dx))[facing]
    return frozenset((x + dx, y + dy) for dx, dy in (turns(*o) for o in form.offsets))


def deployable(level):
    data = level["mapData"]
    return [(col, row) for row, line in enumerate(reversed(data["map"])) for col, index in enumerate(line)
            if data["tiles"][index]["buildableType"] in ("MELEE", "ALL")]


def place(battle, level, routes, catalogue, ground_only):
    roster = []
    excluded = []
    for piece in battle["roster"]:
        form = catalogue.form(piece["chessId"])
        if form is None or (ground_only and form.kind == "lord"):
            excluded.append(piece["instId"])
        else:
            roster.append((piece, form))
    cells = deployable(level)
    occupied = set()
    placements = []
    ground, air = Counter(), Counter()
    for spawn in battle["spawns"]:
        target = air if spawn["flying"] else ground
        target.update(routes[spawn["routeIndex"]].cells())
    # Reserve air coverage first, then place durable blockers.
    roster.sort(key=lambda pair: (pair[1].kind == "lord", pair[1].block, pair[1].stats.hp,
                                  -pair[0]["instId"]), reverse=True)
    limit = min(level["options"]["characterLimit"], catalogue.season["constData"]["maxBattleChessCnt"])
    for piece, form in roster[:limit]:
        def merit(candidate):
            cell, facing = candidate
            area = attack_area(form, cell, facing)
            air_score = sum(air[tile] for tile in area) if form.kind == "lord" else 0
            ground_score = sum(ground[tile] for tile in area)
            front = ground[cell] * form.block
            return (air_score * 3 + ground_score + front, cell[0], -cell[1], -facing)
        chosen = max(((cell, facing) for cell in cells if cell not in occupied for facing in range(4)),
                     key=merit, default=None)
        if chosen is None or merit(chosen)[0] == 0:
            excluded.append(piece["instId"])
            continue
        cell, facing = chosen
        occupied.add(cell)
        placements.append(Defender(piece["instId"], piece["chessId"], cell, facing,
                                   attack_area(form, cell, facing), form, form.stats.hp))
    excluded.extend(piece["instId"] for piece, _ in roster[limit:])
    return placements, sorted(excluded)


def cooldown(interval):
    return max(1, math.ceil(interval / TICK - 1e-9))


def damage(attack, defense, resistance=None):
    if resistance is None:
        return max(attack * 0.05, attack - defense)
    return max(attack * 0.05, attack * (1 - resistance / 100))


def simulate(battle, level, catalogue, ground_only=False):
    routes = [Route.parse(row) for row in battle["routes"]]
    placements, excluded = place(battle, level, routes, catalogue, ground_only)
    units = {unit.instance: unit for unit in placements}
    blockers = {unit.cell: unit.instance for unit in placements if unit.form.block}
    multiplier = level["options"]["moveMultiplier"]
    if not math.isfinite(multiplier) or multiplier <= 0:
        raise ValueError("invalid level move multiplier")
    pending = []
    for spec in battle["spawns"]:
        route = routes[spec["routeIndex"]]
        stats, speed = catalogue.enemy(spec["enemyKey"], spec["level"])
        stops = () if spec["flying"] else tuple(route.block_points(blockers))
        enemy = Enemy(spec["id"], spec["flying"], route, speed * multiplier, stats, stats.hp, stops)
        pending.append((math.ceil(spec["spawnSeconds"] / TICK - 1e-9), enemy))
    pending.sort(key=lambda pair: (pair[0], pair[1].instance))
    active = {}
    escaped, defeated = [], []
    cursor = 0
    for tick in range(6001):
        while cursor < len(pending) and pending[cursor][0] == tick:
            enemy = pending[cursor][1]
            active[enemy.instance] = enemy
            cursor += 1
        blocked = Counter()
        for enemy in active.values():
            if enemy.target is not None and units[enemy.target].hp > 0:
                blocked[enemy.target] += 1
            else:
                enemy.target = None
        for enemy in list(active.values()):
            if enemy.target is None:
                end = enemy.distance + enemy.speed * TICK
                for dist, unit in enemy.stops:
                    piece = units[unit]
                    if enemy.distance <= dist <= end and piece.hp > 0 and blocked[unit] < piece.form.block:
                        end = dist
                        enemy.target = unit
                        blocked[unit] += 1
                        break
                enemy.distance = end
            if enemy.distance >= enemy.route.distances[-1]:
                escaped.append(enemy.instance)
                del active[enemy.instance]
        for unit in units.values():
            if unit.hp <= 0 or unit.ready > tick:
                continue
            options = [enemy for enemy in active.values() if
                       (not enemy.flight or unit.form.kind == "lord")
                       and enemy.route.cell(enemy.distance) in unit.coverage]
            if not options:
                continue
            enemy = min(options, key=lambda target: (target.route.distances[-1] - target.distance, target.instance))
            atk = unit.form.stats.atk
            if unit.form.kind == "lord" and enemy.target != unit.instance:
                atk *= 0.8
            res = enemy.stats.resistance if unit.form.kind == "artsfghter" else None
            enemy.hp -= damage(atk, enemy.stats.defense, res)
            unit.ready = tick + cooldown(unit.form.stats.interval)
            if enemy.hp <= 0:
                defeated.append(enemy.instance)
                del active[enemy.instance]
        for enemy in active.values():
            if enemy.target is not None and enemy.ready <= tick:
                unit = units[enemy.target]
                if unit.hp > 0:
                    unit.hp -= damage(enemy.stats.atk, unit.form.stats.defense)
                    enemy.ready = tick + cooldown(enemy.stats.interval)
        if cursor == len(pending) and not active:
            return {
                "defeated": sorted(defeated), "escaped": sorted(escaped), "ticks": tick,
                "placements": [{"instance": u.instance, "chessId": u.chess, "col": u.cell[0], "row": u.cell[1],
                                "facing": FACING[u.facing], "hp": round(max(0.0, u.hp), 2)} for u in placements],
                "excludedRoster": excluded,
            }
    raise RuntimeError("unresolved enemies at simulation timeout; no battle report was emitted")
