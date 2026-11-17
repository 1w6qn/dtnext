"""Read-only connection and source observations from the running native client.

Only an existing bridge and its main-thread queue are used. This module does
not launch/restart/inject the game, register hooks, send game requests or start
a battle. A completed paged observation is distinct from a queued Lua command.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import math
import re
import time
import uuid
from pathlib import Path

from bootstrap import WORK, REPO, VERSIONS, digest
from compile_act3 import compile_catalogue, encode
from native_transport import NativeBridge, DEFAULT_PIPE, NativeTransportError


HERE = Path(__file__).resolve().parent
SECTIONS = {'client', 'scene', 'nativeDefaults', 'constants', 'hotfixSlots',
            'skillTriggerDataList', 'skillRangeDict', 'versions', 'activeAutoChess'}
SINGLE_SECTIONS = SECTIONS - {'skillTriggerDataList', 'skillRangeDict', 'versions'}
MAX_PACKET_BYTES = 3000
MAX_PACKETS = 400
PACKET_SCHEMA = 'doctoratenext.native-packet.v1'
SNAPSHOT_SCHEMA = 'doctoratenext.native-observation.v1'


class NativeSnapshotError(RuntimeError):
    pass


def require(condition, message):
    if not condition:
        raise NativeSnapshotError(message)


def integer(value, minimum, maximum):
    return isinstance(value, int) and not isinstance(value, bool) and minimum <= value <= maximum


class PacketCollector:
    """Reassemble one request; never use an event-ring cursor as completeness."""
    def __init__(self, request_id):
        self.request_id = request_id
        self.rows = {}
        self.counts = {}
        self.completion = None
        self.events = []

    def feed(self, event):
        if event.get('plugin') != 'stronghold-native' or event.get('kind') != 'snapshot':
            return False
        raw = event.get('text')
        require(isinstance(raw, str) and len(raw.encode('utf-8')) <= MAX_PACKET_BYTES,
                'Native snapshot event exceeded its bounded packet size')
        try:
            packet = json.loads(raw)
        except (ValueError, TypeError) as error:
            raise NativeSnapshotError('Native snapshot packet was invalid or truncated') from error
        require(isinstance(packet, dict), 'Invalid native snapshot envelope')
        if packet.get('requestId') != self.request_id:
            return False
        require(packet.get('schema') == PACKET_SCHEMA, 'Unknown native snapshot packet schema')
        section = packet.get('section')
        require(section in SECTIONS | {'complete'}, 'Unknown native snapshot section')
        count, index = packet.get('count'), packet.get('index')
        require(integer(count, 1, MAX_PACKETS) and integer(index, 0, count - 1), 'Invalid native packet index/count')
        require('value' in packet, 'Native packet has no value')
        # Reject non-finite payload numbers before retaining or publishing them.
        try:
            encode(packet)
        except ValueError as error:
            raise NativeSnapshotError('Native packet contains non-finite data') from error
        if section == 'complete':
            require(index == 0 and count == 1, 'Invalid native completion envelope')
            value = packet['value']
            require(isinstance(value, dict) and value.get('readOnly') is True, 'Native completion must declare read-only scope')
            declared = value.get('sections')
            failures = value.get('failures')
            require(isinstance(declared, dict) and set(declared) == SECTIONS, 'Native completion has an unexpected section set')
            require(all(integer(n, 0, MAX_PACKETS - 1) for n in declared.values()), 'Invalid native section count')
            total = sum(declared.values())
            require(total < MAX_PACKETS and value.get('packetCount') == total, 'Native completion packet count mismatch')
            require(isinstance(failures, dict) and set(failures) <= SECTIONS, 'Invalid native section failures')
            require(all(isinstance(v, str) and len(v.encode('utf-8')) <= 1024 for v in failures.values()),
                    'Invalid native section error')
            require(all(declared[name] == 0 for name in failures), 'Failed native section cannot contain partial rows')
            require(self.completion is None or self.completion == value, 'Conflicting native completion packets')
            self.completion = value
        else:
            require(self.counts.get(section, count) == count, 'Conflicting native section counts')
            self.counts[section] = count
            rows = self.rows.setdefault(section, {})
            require(index not in rows or rows[index] == packet['value'], 'Conflicting duplicate native packet')
            if index not in rows:
                require(sum(len(v) for v in self.rows.values()) < MAX_PACKETS, 'Native packet budget exceeded')
                rows[index] = packet['value']
        # An exact duplicated packet is idempotent; retain only first-seen event IDs.
        seq = event.get('seq')
        if not any(item.get('seq') == seq for item in self.events):
            self.events.append({key: event[key] for key in ('seq', 'at_ms', 'plugin', 'kind', 'text') if key in event})
        return True

    @property
    def complete(self):
        if self.completion is None:
            return False
        for name, count in self.completion['sections'].items():
            if self.counts.get(name, 0) != count or set(self.rows.get(name, {})) != set(range(count)):
                return False
        return True

    def finish(self):
        require(self.complete, 'Native snapshot is incomplete; a queued acknowledgement is not a completed observation')
        return {name: [self.rows[name][i] for i in range(count)] if count else []
                for name, count in self.completion['sections'].items()}


def bridge_path(value=None):
    path = Path(value) if value is not None else REPO / 'target/debug/il2cpp-bridge.exe'
    require(path.is_file(), f'Native bridge executable is missing: {path}')
    return path.resolve()


def read_status(bridge):
    ping = bridge.call('bridge_ping')
    require(ping.get('pong') is True, 'The native bridge did not acknowledge its connection')
    return {'schema': 'doctoratenext.native-connection.v1', 'server': bridge.server_info,
            'bridge': bridge.call('bridge_info'), 'lua': bridge.call('bridge_lua_status'),
            'game': bridge.call('game_state'), 'battle': bridge.call('battle_state'),
            'transportConnected': True, 'nativeTrainingReady': False}


def status(bridge_exe=None, pipe=DEFAULT_PIPE, timeout_ms=5000):
    with NativeBridge(bridge_path(bridge_exe), pipe=pipe, timeout_ms=timeout_ms) as bridge:
        return read_status(bridge)


def collect_snapshot(bridge, code, request_id, timeout_ms=10000):
    baseline = bridge.call('bridge_events', {'plugin': 'stronghold-native', 'limit': 1})
    cursor = baseline.get('lastSeq')
    require(integer(cursor, 0, 2**63 - 1), 'Native event stream has no valid sequence cursor')
    before = cursor
    acknowledgement = bridge.call('bridge_lua_eval', {'code': code, 'chunk': 'stronghold-native-' + request_id})
    require(acknowledgement.get('queued') is True, 'Native snapshot was not queued on the main thread')
    collector = PacketCollector(request_id)
    deadline = time.monotonic() + timeout_ms / 1000
    polls = 0
    while time.monotonic() < deadline and not collector.complete:
        remaining = max(100, min(5000, math.ceil((deadline - time.monotonic()) * 1000)))
        batch = bridge.call('bridge_events', {'plugin': 'stronghold-native', 'since': cursor, 'limit': 128}, timeout_ms=remaining)
        polls += 1
        require(isinstance(batch.get('events'), list) and len(batch['events']) <= 128, 'Invalid native event page')
        for event in batch['events']:
            require(isinstance(event, dict) and integer(event.get('seq'), 0, 2**63 - 1), 'Invalid native event sequence')
            # lastSeq is a global high-water mark, not a pagination cursor.
            # Advancing to it could skip the second page of this very capture.
            cursor = max(cursor, event['seq'])
            collector.feed(event)
        if not collector.complete:
            time.sleep(min(.1, max(0, deadline - time.monotonic())))
    sections = collector.finish()
    return sections, collector, {'queuedAcknowledgement': acknowledgement, 'startSequence': before,
                                 'lastConsumedSequence': cursor, 'eventPolls': polls}


def compare_source(sections):
    catalogue = compile_catalogue()  # verifies the fixed source URL and hash
    activity = json.loads((WORK / 'data/act3/activity_table.json').read_text(encoding='utf-8'))
    shared = activity['autoChessData']
    fields = ('profession', 'subProfessionId', 'charId', 'skillIndex', 'skillTriggerTypes')
    rows = [{key: row.get(key) for key in fields} for row in sections['skillTriggerDataList']]
    ranges = {}
    for row in sections['skillRangeDict']:
        require(isinstance(row.get('key'), str) and row['key'] not in ranges, 'Duplicated or invalid native skill range key')
        require(isinstance(row.get('rangeId'), str), 'Invalid native skill range identity')
        ranges[row['key']] = row['rangeId']
    versions = {row['versionId']: row['activityId'] for row in sections['versions']}
    target = VERSIONS['target']
    checks = {'triggerRowsMatch': rows == shared['skillTriggerDataList'],
              'customRangesMatch': ranges == shared['skillRangeDict'],
              'targetVersionMatch': versions.get(target['version']) == target['activity']}
    return {'catalogueId': catalogue['catalogueId'], 'dataCommit': target['dataCommit'],
            'activitySha256': digest(WORK / 'data/act3/activity_table.json'),
            'checks': checks, 'matched': all(checks.values()),
            'nativeTriggerRows': len(rows), 'nativeCustomRanges': len(ranges),
            'sourceTriggerRows': len(shared['skillTriggerDataList']), 'sourceCustomRanges': len(shared['skillRangeDict'])}


def binary_identity(client):
    require(client.get('product') == 'Arknights' and client.get('isBatchMode') is False,
            'The bridge is not connected to the normal native Arknights client')
    data_path = Path(client['dataPath']).resolve()
    require(data_path.name == 'Arknights_Data', 'Unexpected native client data directory')
    files = {'gameAssembly': data_path.parent / 'GameAssembly.dll',
             'metadata': data_path / 'il2cpp_data/Metadata/global-metadata.dat',
             'executable': data_path.parent / 'Arknights.exe'}
    result = {}
    for key, path in files.items():
        require(path.is_file(), f'Native client identity input is missing: {path.name}')
        result[key] = {'path': str(path), 'bytes': path.stat().st_size, 'sha256': digest(path)}
    return result


def capture(bridge_exe=None, pipe=DEFAULT_PIPE, timeout_ms=10000):
    executable = bridge_path(bridge_exe)
    request_id = uuid.uuid4().hex
    lua = HERE / 'native_snapshot.lua'
    code = 'local REQUEST_ID = ' + json.dumps(request_id) + '\n' + lua.read_text(encoding='utf-8')
    with NativeBridge(executable, pipe=pipe, timeout_ms=min(timeout_ms, 5000)) as bridge:
        before = read_status(bridge)
        require(before['lua'].get('installed') is True, 'The existing native Lua bridge is not installed')
        sections, collector, transfer = collect_snapshot(bridge, code, request_id, timeout_ms=timeout_ms)
        after_game = bridge.call('game_state')
    failures = collector.completion['failures']
    require(not failures, f'Native snapshot sections failed: {sorted(failures)}')
    require(all(len(sections[name]) == 1 for name in SINGLE_SECTIONS), 'Missing native singleton section')
    client = sections['client'][0]
    binaries = binary_identity(client)
    comparison = compare_source(sections)
    observation = {'schema': SNAPSHOT_SCHEMA, 'requestId': request_id, 'client': client,
                   'sections': sections, 'completion': collector.completion,
                   'before': before, 'afterGame': after_game, 'transfer': transfer,
                   'nativeClientConnected': True, 'sourceComparison': comparison,
                   'nativeRuleDataMatched': comparison['matched'],
                   'nativeActionExecutionImplemented': False, 'nativeTrainingReady': False,
                   'targetEnvironmentReady': False, 'trainingAllowed': False,
                   'nativeTriggerSemanticsVerified': False,
                   'scope': 'Read-only live client state and loaded rule data, not reset/step or battle execution'}
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
    destination = WORK / 'native' / f'capture-{stamp}-{request_id[:8]}'
    payloads = {'observation.json': encode(observation), 'events.json': encode(collector.events),
                'probe.lua': code.encode('utf-8')}
    manifest = {'schema': 'doctoratenext.native-capture.v1', 'requestId': request_id,
                'sources': {'client': binaries, 'bridgeExecutable': {'path': str(executable), 'sha256': digest(executable)},
                            'adapters': {name: digest(HERE / name) for name in
                                         ('native_client.py', 'native_transport.py', 'native_snapshot.lua')}},
                'files': {name: hashlib.sha256(raw).hexdigest() for name, raw in payloads.items()},
                'readOnly': True, 'nativeClientConnected': True, 'trainingAllowed': False}
    payloads['manifest.json'] = encode(manifest)
    destination.mkdir(parents=True, exist_ok=False)
    for name, raw in payloads.items():
        with (destination / name).open('xb') as stream:
            stream.write(raw)
    summary = {'status': 'connected', 'nativeClientConnected': True, 'clientVersion': client['version'],
               'processId': client.get('processId'), 'scene': sections['scene'][0]['name'],
               'nativeDefaultTriggers': sections['nativeDefaults'][0], 'nativeConstants': sections['constants'][0],
               'sourceComparison': comparison, 'activeAutoChess': sections['activeAutoChess'][0],
               'directory': str(destination), 'manifest': str(destination / 'manifest.json'),
               'observation': str(destination / 'observation.json'),
               'nativeActionExecutionImplemented': False, 'nativeTrainingReady': False,
               'nativeTriggerSemanticsVerified': False, 'trainingAllowed': False}
    (WORK / 'reports').mkdir(parents=True, exist_ok=True)
    (WORK / 'reports/native-client.json').write_bytes(encode(summary))
    return summary


def verified_trigger_evidence():
    """Read sealed observed defaults; no game call or native-semantic inference."""
    index = json.loads((WORK / 'reports/native-client.json').read_text(encoding='utf-8'))
    directory = Path(index['directory']).resolve()
    require(directory.parent == (WORK / 'native').resolve(), 'Native observation index escapes its capture directory')
    manifest = json.loads((directory / 'manifest.json').read_text(encoding='utf-8'))
    require(manifest.get('schema') == 'doctoratenext.native-capture.v1' and manifest.get('readOnly') is True,
            'Invalid native observation manifest')
    require(set(manifest.get('files', {})) == {'observation.json', 'events.json', 'probe.lua'},
            'Native capture must retain observation, packets and the exact executed probe')
    for name, sha in manifest['files'].items():
        require(digest(directory / name) == sha, f'Native capture payload drifted: {name}')
    observation = json.loads((directory / 'observation.json').read_text(encoding='utf-8'))
    require(observation.get('schema') == SNAPSHOT_SCHEMA and observation.get('nativeClientConnected') is True
            and observation.get('nativeTriggerSemanticsVerified') is False and observation.get('trainingAllowed') is False,
            'Invalid native observation readiness claims')
    require(observation['client']['product'] == 'Arknights' and observation['client']['isBatchMode'] is False,
            'Default-trigger evidence must come from the normal native client')
    comparison = compare_source(observation['sections'])
    require(comparison['matched'], 'Observed native rule data differs from pinned target inputs')
    defaults = observation['sections']['nativeDefaults'][0]
    require(isinstance(defaults, list) and 0 < len(defaults) <= 32, 'Missing observed native default triggers')
    names = set()
    for row in defaults:
        require(isinstance(row, dict) and isinstance(row.get('name'), str)
                and re.fullmatch(r'[A-Z][A-Z_0-9]*', row['name']) is not None
                and row['name'] not in names and integer(row.get('value'), 0, 255),
                'Invalid or duplicated observed native default trigger')
        names.add(row['name'])
    return {'schema': 'doctoratenext.native-trigger-evidence.v1',
            'clientVersion': observation['client']['version'], 'dataCommit': comparison['dataCommit'],
            'observationSha256': digest(directory / 'observation.json'),
            'captureManifestSha256': digest(directory / 'manifest.json'),
            'defaultTriggers': defaults, 'nativeTriggerSemanticsVerified': False}
