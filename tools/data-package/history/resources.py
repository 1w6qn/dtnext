"""Index all commits reachable from locally mirrored heads/tags, without reading blobs."""
import argparse
import collections
import contextlib
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile

SCHEMA = """
PRAGMA foreign_keys=ON;
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE commits (
    id INTEGER PRIMARY KEY, sha TEXT NOT NULL UNIQUE, tree TEXT NOT NULL,
    first_parent INTEGER REFERENCES commits, committed_at TEXT NOT NULL,
    subject TEXT NOT NULL, client_version TEXT, data_version TEXT
);
CREATE INDEX commits_version ON commits(data_version);
CREATE TABLE parents (
    commit_id INTEGER REFERENCES commits, position INTEGER, parent_id INTEGER REFERENCES commits,
    PRIMARY KEY (commit_id, position)
) WITHOUT ROWID;
CREATE TABLE refs (
    name TEXT PRIMARY KEY, object_sha TEXT NOT NULL, commit_id INTEGER REFERENCES commits
) WITHOUT ROWID;
CREATE TABLE paths (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
CREATE TABLE changes (
    commit_id INTEGER REFERENCES commits, path_id INTEGER REFERENCES paths,
    status TEXT NOT NULL CHECK(status IN ('A','M','D','T')),
    old_mode TEXT, old_oid TEXT, mode TEXT, oid TEXT,
    PRIMARY KEY (commit_id, path_id)
) WITHOUT ROWID;
CREATE INDEX changes_by_path ON changes(path_id,commit_id);
CREATE TABLE current_files (
    path_id INTEGER PRIMARY KEY REFERENCES paths, mode TEXT NOT NULL, oid TEXT NOT NULL,
    changed_in INTEGER NOT NULL REFERENCES commits
);
CREATE VIEW releases AS
SELECT committed_at, sha, client_version, data_version, subject
FROM commits WHERE data_version IS NOT NULL;
CREATE VIEW resources AS
SELECT p.path, CASE WHEN f.path_id IS NULL THEN 'historical' ELSE 'current' END AS presence,
       f.mode, f.oid, c.sha AS last_changed_sha
FROM paths p LEFT JOIN current_files f ON f.path_id=p.id
LEFT JOIN commits c ON c.id=f.changed_in WHERE p.path GLOB 'zh_CN/*';
CREATE VIEW resource_history AS
SELECT p.path, c.sha, c.committed_at, c.data_version, x.status, x.old_mode, x.old_oid, x.mode, x.oid
FROM changes x JOIN paths p ON p.id=x.path_id JOIN commits c ON c.id=x.commit_id
WHERE p.path GLOB 'zh_CN/*';
"""
SNAPSHOT = """
WITH RECURSIVE lineage(id) AS (
    SELECT id FROM commits WHERE sha=?
    UNION ALL
    SELECT c.first_parent FROM commits c JOIN lineage l ON c.id=l.id
    WHERE c.first_parent IS NOT NULL
), ranked AS (
    SELECT x.*, row_number() OVER (PARTITION BY path_id ORDER BY x.commit_id DESC) AS r
    FROM changes x JOIN lineage l ON l.id=x.commit_id
)
SELECT path_id, mode, oid, commit_id FROM ranked WHERE r=1 AND oid IS NOT NULL
"""

# Parsed as written in Git subjects; do not normalize underscores or derive versions from dates.
VERSION = re.compile(r"\bClient\s*[:：]\s*(\d+(?:\.\d+)+)\s+Data\s*[:：]\s*(\S+)", re.I)
DATA_ONLY = re.compile(r"\bData\s*[:：]\s*(\d{2}(?:-\d{2}){5}[-_][0-9a-f]+)", re.I)


class Source:
    def __init__(self, path):
        self.cmd = ["git", "-c", f"safe.directory={path.resolve().as_posix()}", "--no-replace-objects",
                    "--no-lazy-fetch", "-C", str(path)]

    def git(self, *args):
        return subprocess.check_output([*self.cmd, *args])

    def revision(self, ref):
        return self.git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}").decode().strip()

    def tree(self, sha):
        result = {}
        for record in self.git("ls-tree", "-r", "-z", sha).split(b"\0"):
            if record:
                header, path = record.split(b"\t", 1)
                mode, _, oid = header.decode().split()
                result[path.decode("utf-8")] = (mode, oid)
        return result

    def history(self, advertised):
        return self.git("log", "--topo-order", "--reverse", "--format=%H%x00%T%x00%P%x00%cI%x00%s%x00",
                        *sorted(set(advertised)), "--").decode("utf-8").splitlines()

    def differences(self, rows):
        # Supply explicit parent lists: each merge is relative to its FIRST parent,
        # but every reachable side commit is also indexed using its own parent.
        payload = "".join(f"{sha} {parents.split()[0]}\n" if parents else f"{sha}\n"
                          for sha, _, parents, _, _, _ in rows).encode()
        scratch = Path(__file__).resolve().parents[3] / "tmp"
        scratch.mkdir(exist_ok=True)
        with tempfile.TemporaryFile(dir=scratch) as request:
            request.write(payload)
            request.seek(0)
            with subprocess.Popen([*self.cmd, "diff-tree", "--stdin", "--root", "--always", "-r", "--raw",
                                   "-z", "--no-abbrev", "--no-renames"], stdin=request,
                                  stdout=subprocess.PIPE) as proc:
                buffer = b""
                sha = None
                change = None
                while block := proc.stdout.read(65536):
                    fields = (buffer + block).split(b"\0")
                    buffer = fields.pop()
                    for field in fields:
                        if change is not None:
                            yield sha, field.decode("utf-8"), change
                            change = None
                        elif field.startswith(b":"):
                            before, after, old_oid, oid, status = field[1:].decode().split()
                            if sha is None or status not in {"A", "M", "D", "T"}:
                                raise ValueError(f"unexpected diff header: {field!r}")
                            change = (status, before if before != "000000" else None,
                                      old_oid if old_oid.strip("0") else None, after if after != "000000" else None,
                                      oid if oid.strip("0") else None)
                        elif field:
                            sha = field.decode("ascii").strip()
                            yield sha, None, None
                if buffer or change is not None or proc.wait():
                    raise ValueError("incomplete git diff-tree output")


def build(repo, output, head):
    source = Source(repo)
    if source.git("rev-parse", "--is-shallow-repository").strip() != b"false":
        raise ValueError("shallow history is not complete")
    refs = []
    for row in source.git("for-each-ref", "--format=%(refname)%09%(objectname)", "refs/heads", "refs/tags").decode().splitlines():
        name, oid = row.split("\t")
        try:
            sha = source.revision(oid)
        except subprocess.CalledProcessError:
            if name.startswith("refs/heads/"):
                raise
            sha = None  # non-commit tag, still recorded
        refs.append((name, oid, sha))
    head_sha = source.revision(head)
    rows = [line.split("\0") for line in source.history([head_sha, *(s for _, _, s in refs if s)])]
    ids, paths = {}, {}
    output.parent.mkdir(parents=True, exist_ok=True)
    staging = tempfile.NamedTemporaryFile(dir=output.parent, prefix=".index-", delete=False)
    staging.close()
    tmp = Path(staging.name)
    try:
        with contextlib.closing(sqlite3.connect(tmp)) as db:
            db.executescript(SCHEMA)
            with db:
                for i, (sha, tree, parents, date, subject, _) in enumerate(rows, 1):
                    parent_ids = [ids[p] for p in parents.split()]
                    version = VERSION.search(subject)
                    fallback = DATA_ONLY.search(subject)
                    client, data = version.groups() if version else (None, fallback[1] if fallback else None)
                    db.execute("INSERT INTO commits VALUES(?,?,?,?,?,?,?,?)",
                               (i, sha, tree, parent_ids[0] if parent_ids else None, date, subject, client, data))
                    db.executemany("INSERT INTO parents VALUES(?,?,?)",
                                   ((i, j, p) for j, p in enumerate(parent_ids, 1)))
                    ids[sha] = i

                db.executemany("INSERT INTO refs VALUES(?,?,?)",
                               ((name, oid, ids.get(sha)) for name, oid, sha in refs))
                db.executemany("INSERT INTO meta VALUES(?,?)",
                               [("schema_version", "1"), ("head_ref", head), ("head_sha", head_sha),
                                ("origin", "https://github.com/Kengxxiao/ArknightsGameData")])
                seen, added = [], []
                for sha, path, change in source.differences(rows):
                    if path is None:
                        seen.append(sha)
                        continue
                    if path not in paths:
                        paths[path] = len(paths) + 1
                        db.execute("INSERT INTO paths VALUES(?,?)", (paths[path], path))
                    added.append((ids[sha], paths[path], *change))
                    if len(added) >= 8000:
                        db.executemany("INSERT INTO changes VALUES(?,?,?,?,?,?,?)", added)
                        added.clear()
                db.executemany("INSERT INTO changes VALUES(?,?,?,?,?,?,?)", added)
                if seen != list(ids):
                    raise ValueError(f"git stream lost or reordered commits: expected {len(ids)}, received {len(seen)}")
                db.execute("INSERT INTO current_files " + SNAPSHOT, (head_sha,))
                names = {v: k for k, v in paths.items()}
                checks = {head_sha, *(s for _, _, s in refs if s), *(r[0] for r in rows[::max(1, len(rows)//20)]),
                          *(r[0] for r in rows if len(r[2].split()) > 1)}
                for sha in sorted(checks):
                    actual = {names[p]: (mode, oid) for p, mode, oid, _ in db.execute(SNAPSHOT, (sha,))}
                    if actual != source.tree(sha):
                        raise ValueError(f"snapshot does not match Git tree: {sha}")
            if db.execute("PRAGMA integrity_check").fetchone() != ("ok",) or db.execute("PRAGMA foreign_key_check").fetchone():
                raise ValueError("SQLite integrity check failed")
            counts = dict(db.execute("SELECT presence, count(*) FROM resources GROUP BY presence"))
            stats = {"head": head_sha, "commits": len(ids), "verified_trees": len(checks),
                     "refs": [r[0] for r in refs], "resources": counts,
                     "resource_changes": db.execute("SELECT count(*) FROM resource_history").fetchone()[0],
                     "version_labeled_commits": db.execute("SELECT count(*) FROM releases").fetchone()[0],
                     "oldest_commit": rows[0][3], "head_date": rows[ids[head_sha]-1][3]}
        os.replace(tmp, output)
        return stats
    finally:
        tmp.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subs = parser.add_subparsers(dest="command", required=True)
    b = subs.add_parser("build")
    b.add_argument("repo", type=Path)
    b.add_argument("output", type=Path)
    b.add_argument("--head", default="HEAD")
    s = subs.add_parser("snapshot")
    s.add_argument("database", type=Path)
    s.add_argument("revision", help="full commit SHA, exact data version, ref name or HEAD")
    s.add_argument("--prefix", default="zh_CN/")
    args = parser.parse_args()
    if args.command == "build":
        print(json.dumps(build(args.repo, args.output, args.head), ensure_ascii=False, indent=2))
        return
    with contextlib.closing(sqlite3.connect(args.database.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        if args.revision == "HEAD":
            matches = db.execute("SELECT value FROM meta WHERE key='head_sha'").fetchall()
        else:
            matches = db.execute("""
                SELECT sha FROM commits WHERE sha=? OR data_version=?
                UNION SELECT c.sha FROM refs r JOIN commits c ON c.id=r.commit_id WHERE r.name=?
            """, (args.revision,) * 3).fetchall()
        if len(matches) != 1:
            parser.error("revision not found or ambiguous; use a full commit SHA")
        for path, mode, oid in db.execute(
            "SELECT p.path,s.mode,s.oid FROM (" + SNAPSHOT + ") s JOIN paths p ON p.id=s.path_id "
            "WHERE substr(p.path,1,length(?))=? ORDER BY p.path",
            (matches[0][0], args.prefix, args.prefix),
        ):
            print(json.dumps({"path": path, "mode": mode, "oid": oid}, ensure_ascii=True))


if __name__ == "__main__":
    main()
