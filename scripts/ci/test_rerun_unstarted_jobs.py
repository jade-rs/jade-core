import unittest

from rerun_unstarted_jobs import MAX_ATTEMPTS, reason_to_leave

NO_RUNNER = 'The job was not acquired by Runner of type hosted even after multiple attempts'


def job(name, conclusion, *messages, runner=None):
    return {'name': name, 'conclusion': conclusion, 'runner_name': runner, 'messages': messages}


class RerunTests(unittest.TestCase):
    def reason(self, *jobs, attempt=1, newest=7):
        return reason_to_leave({'id': 7, 'run_attempt': attempt}, jobs, lambda item: item['messages'], newest)

    def test_only_jobs_without_a_runner_are_run_again(self):
        passed = job('lint', 'success', runner='GitHub Actions 1')
        missing = job('xlsx-native', 'cancelled', NO_RUNNER)
        self.assertIsNone(self.reason(passed, missing))
        self.assertIsNone(self.reason(job('xlsx-native', 'failure', NO_RUNNER)))
        for other in (
            job('test', 'failure', 'Process completed with exit code 1.', runner='GitHub Actions 2'),
            job('windows', 'cancelled', 'The job has exceeded the maximum execution time', runner='GitHub Actions 3'),
            job('fuzz', 'cancelled', 'Canceling since a higher priority waiting request exists'),
            job('fuzz', 'cancelled'),
        ):
            with self.subTest(other=other):
                self.assertIn('another reason', self.reason(passed, missing, other))

    def test_a_finished_replaced_or_exhausted_run_is_left(self):
        missing = job('xlsx-native', 'cancelled', NO_RUNNER)
        self.assertIn('no job', self.reason(job('lint', 'success'), job('extra', 'skipped')))
        self.assertIn('replaced', self.reason(missing, newest=8))
        self.assertIn('already', self.reason(missing, attempt=MAX_ATTEMPTS))


if __name__ == '__main__':
    unittest.main()
