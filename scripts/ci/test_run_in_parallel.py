from contextlib import redirect_stdout
import io
import unittest

import run_in_parallel


class Output(io.TextIOWrapper):
    def __init__(self):
        super().__init__(io.BytesIO(), encoding='utf-8', newline='\n')

    def text(self):
        self.flush()
        return self.buffer.getvalue().decode()


class RunInParallel(unittest.TestCase):
    def run_commands(self, *commands):
        output = Output()
        with redirect_stdout(output):
            try:
                run_in_parallel.main(['--jobs', '3'], commands)
                failure = None
            except SystemExit as error:
                failure = str(error)
        return failure, output.text()

    def test_output_keeps_the_order_of_the_commands(self):
        failure, output = self.run_commands(
            'python -c "import time; time.sleep(.3); print(1)"', '', 'python -c "print(2)"')
        self.assertIsNone(failure)
        self.assertLess(output.index('\n1'), output.index('\n2'))
        self.assertIn('2 commands passed', output)

    def test_one_failure_fails_the_step_after_running_the_rest(self):
        failure, output = self.run_commands(
            'python -c "raise SystemExit(3)"', 'python -c "print(\'after\')"', 'no-such-command-here')
        self.assertIn('2 of 3 commands failed', failure)
        self.assertIn('raise SystemExit(3)', failure)
        self.assertIn('no-such-command-here', failure)
        self.assertIn('FAIL (3)', output)
        self.assertIn('\nafter', output)

    def test_no_commands_is_an_error(self):
        failure, _ = self.run_commands('', '  ')
        self.assertEqual(failure, 'No commands to run')


if __name__ == '__main__':
    unittest.main()
