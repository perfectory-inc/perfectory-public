"""A run takes the size of the one before it, and twice what that one was short of (foundation_dagster/run_sizes.py)."""

import json
import unittest

from foundation_dagster import run_sizes
from foundation_dagster.run_sizes import DISK, FIRST, MEMORY, next_size

GIB = 1024
# The whole GiB each of Fargate's CPU sizes takes, up to a lane's largest (docs.aws.amazon.com/AmazonECS/latest/developerguide/
# task-cpu-memory-error.html).
FARGATE = {256: (1, 2), 512: (1, 4), 1024: (2, 8), 2048: (4, 16), 4096: (8, 16)}


def size(cpu, gib, disk=21):
    return {"cpu": cpu, "memory": gib * GIB, "ephemeral_storage_gib": disk}


class ARunTakesTheSizeOfTheOneBefore(unittest.TestCase):
    def test_the_first_run_gets_the_first_size(self):
        self.assertEqual(next_size(None, None), FIRST)

    def test_after_one_that_was_short_of_nothing_it_is_that_one_s(self):
        for short in (None, ""):
            self.assertEqual(next_size(size(256, 1, 50), short), size(256, 1, 50))

    def test_after_one_that_was_short_it_has_twice_that_and_no_more_of_the_rest(self):
        self.assertEqual(next_size(size(4096, 8, 50), MEMORY), size(4096, 16, 50))
        self.assertEqual(next_size(size(1024, 6), DISK), size(1024, 6, 42))

    def test_it_has_more_cores_only_when_as_many_take_no_such_memory(self):
        self.assertEqual(next_size(size(1024, 4), MEMORY), size(1024, 8))
        self.assertEqual(next_size(size(1024, 8), MEMORY), size(2048, 16))

    def test_the_largest_is_not_passed(self):
        self.assertEqual(next_size(size(2048, 12, 150), MEMORY), size(2048, 16, 150))
        self.assertEqual(next_size(size(4096, 16, 150), DISK), size(4096, 16, 200))
        self.assertEqual(next_size(size(4096, 16, 200), MEMORY), size(4096, 16, 200))

    def test_every_size_it_gives_is_one_fargate_takes(self):
        for cpu, (least, most) in FARGATE.items():
            for gib in range(least, most + 1):
                grown = next_size(size(cpu, gib), MEMORY)
                with self.subTest(cpu=cpu, gib=gib, grown=grown):
                    least_grown, most_grown = FARGATE[grown["cpu"]]
                    self.assertTrue(least_grown * GIB <= grown["memory"] <= most_grown * GIB)

    def test_the_tags_say_the_sizes_and_are_read_back(self):
        tags = {**run_sizes.own_tags(size(512, 3, 40)), run_sizes.TASK_SIZE_TAG: json.dumps(size(4096, 16))}
        self.assertEqual({name: tags[name] for name in run_sizes.OWN.values()},
                         {"ecs/cpu": "512", "ecs/memory": "3072", "ecs/ephemeral_storage": "40"})
        self.assertEqual((run_sizes.own_size(tags), run_sizes.task_size(tags)), (size(512, 3, 40), size(4096, 16)))
        self.assertEqual((run_sizes.own_size({}), run_sizes.task_size({})), (None, None))


if __name__ == "__main__":
    unittest.main()
