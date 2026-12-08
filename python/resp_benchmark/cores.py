import multiprocessing
import os
from itertools import chain
from typing import List


def default_cores() -> List[int]:
    """Return CPU cores allowed for this process (respects taskset / cgroup cpuset on Linux)."""
    if hasattr(os, "sched_getaffinity"):
        try:
            affinity = sorted(os.sched_getaffinity(0))
            if affinity:
                return affinity
        except OSError:
            pass
    return list(range(multiprocessing.cpu_count()))


def parse_range_list(rl: str) -> List[int]:
    def parse_range(r: str):
        r = r.strip()
        if len(r) == 0:
            return []
        parts = r.split("-")
        if len(parts) > 2:
            raise ValueError(f"Invalid range: {r}")
        start = int(parts[0])
        end = int(parts[-1])
        if start < 0 or end < start:
            raise ValueError(f"Invalid range: {r}")
        return range(start, end + 1)

    cores = sorted(set(chain.from_iterable(map(parse_range, rl.split(",")))))
    if not cores:
        raise ValueError(f"Invalid cores range: {rl}")
    return cores


def parse_cores_string(cores: str) -> List[int]:
    if cores.strip() == "":
        return default_cores()
    return parse_range_list(cores)
