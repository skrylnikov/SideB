"""Run an already-built, trusted Vortex benchmark on temporary CLAP splits."""
import argparse
from collections import defaultdict
import os
from pathlib import Path
import subprocess
import tempfile

import numpy as np

from vector_routes import vectors


def bench(binary, data):
    summary = defaultdict(list)
    warnings = set()
    for seed in range(5):
        shuffled = data[np.random.default_rng(seed).permutation(len(data))]
        q, x = np.split(shuffled, [len(data)//5])
        truth = np.argsort(-(q @ x.T), axis=1)[:, :10].astype("<i4")
        with tempfile.TemporaryDirectory() as tmp:
            # Standard fvecs/ivecs records, dimension before each vector.
            for name, y in (("base.fvecs", x), ("query.fvecs", q), ("truth.ivecs", truth)):
                dims = np.full(len(y), y.shape[1], dtype="<i4")
                np.column_stack((dims, y.view("<i4"))).tofile(Path(tmp)/name)
            for method in ("random_selector", "det_lsh", "pyramid", "distributed_scann"):
                for budget in (4, 8):
                    cmd = [binary, "--base", "base.fvecs", "--query", "query.fvecs",
                           "--groundtruth", "truth.ivecs", "--num-groups", "32",
                           "--method", method, "--log", f"out-{method}-{budget}",
                           "--method-param", f"max_query_nodes={budget}"]
                    result = subprocess.run(cmd, cwd=tmp, capture_output=True, text=True,
                                            env={**os.environ, "OMP_NUM_THREADS": "2"}, timeout=60)
                    if result.returncode:
                        raise RuntimeError(result.stderr or result.stdout)
                    warnings.update(result.stderr.splitlines())
                    recall = float(result.stdout.split("Recall@10: ")[1].split()[0])
                    nodes = float(result.stdout.split("Queried nodes/query: mean ")[1].split()[0])
                    summary[method, budget].append((recall, nodes))
    for (method, budget), runs in summary.items():
        print(method, budget, "mean recall@10, mean nodes", np.mean(runs, axis=0).round(5))
    for line in sorted(warnings):
        print(line)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    bench(args.binary.resolve(strict=True), vectors())
