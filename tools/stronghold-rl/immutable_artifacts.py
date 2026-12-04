"""Publish one complete content-addressed directory before updating its report."""
import shutil
import time
from pathlib import Path
from tempfile import TemporaryDirectory


def publish_directory(destination, files, *, allow_extra_files=False):
    """Accept named byte strings or source paths, and verify an existing publication."""
    def verify():
        if not destination.is_dir():
            raise RuntimeError(f'Expected an artifact directory: {destination}')
        if not allow_extra_files and {p.name for p in destination.iterdir()} != set(files):
            raise RuntimeError(f'Existing artifact file set drifted: {destination}')
        for name, source in files.items():
            path = destination / name
            expected = source.read_bytes() if isinstance(source, Path) else source
            if not path.is_file() or path.read_bytes() != expected:
                raise RuntimeError(f'Existing artifact drifted: {path}')

    if destination.exists():
        verify()
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix='.publish-', dir=destination.parent) as temporary:
        stage = Path(temporary) / 'payload'
        stage.mkdir()
        for name, source in files.items():
            if isinstance(source, Path):
                shutil.copyfile(source, stage / name)
            else:
                (stage / name).write_bytes(source)
        try:
            stage.rename(destination)
        except OSError:
            # Another compiler may have completed the same ID while we were staging.
            if not destination.exists():
                raise
            verify()
    return destination


def write_report(path, contents):
    path.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix='.report-', dir=path.parent) as temporary:
        staged = Path(temporary) / 'report'
        staged.write_bytes(contents)
        # Windows can briefly deny replacement while another writer renames the same report.
        deadline = time.monotonic() + 1
        while True:
            try:
                staged.replace(path)
                return
            except PermissionError as error:
                if getattr(error, 'winerror', None) not in (5, 32, 33) or time.monotonic() >= deadline:
                    raise
                time.sleep(0.01)
