"""Run after the frozen builds and comparisons in disposable source copies."""
from pathlib import Path
import subprocess

probe = Path(__file__).with_suffix('.rs').read_text()
for arm in ['frozen', 'lab']:
    root = Path('target') / arm
    path = root / 'src/fast/optimistic.rs'
    original = path.read_text()
    assert original.endswith('\n}\n')
    flush = 'assert!(w.available());' if arm == 'lab' else ''
    try:
        path.write_text(original[:-2] + probe.replace('flush_test_receipt(&mut w);', flush) + '}\n')
        subprocess.run(['cargo', 'test', '--locked', '--lib', 'transport_cost', '--',
                        '--nocapture'], cwd=root, check=True)
    finally:
        path.write_text(original)
