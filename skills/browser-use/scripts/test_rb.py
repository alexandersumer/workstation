import importlib.machinery
import importlib.util
import json
import pathlib
import unittest
from unittest import mock

_path = pathlib.Path(__file__).with_name("rb")
_loader = importlib.machinery.SourceFileLoader("rb", str(_path))
_spec = importlib.util.spec_from_loader("rb", _loader)
assert _spec is not None
rb = importlib.util.module_from_spec(_spec)
_loader.exec_module(rb)

NOT_LOADED = json.dumps({"kind": "error", "code": "not_loaded"})
PAGE = json.dumps({"kind": "page", "text": "x" * 600})


def tabs_reply(active):
    return json.dumps({"kind": "tabs", "tabs": [
        {"tabId": "work", "url": "https://bitbucket.org/x", "active": active == "work"},
        {"tabId": "park", "url": rb.PARK_URL, "active": active == "park"},
    ]})


class Browser:
    """Fake CLI: the active tab answers not_loaded, background tabs answer pages."""

    def __init__(self, active):
        self.active = active
        self.calls = []

    def __call__(self, args):
        self.calls.append(args)
        command = args[0]
        if command == "tabs":
            return 0, tabs_reply(self.active), ""
        if command == "select":
            self.active = args[1]
            return 0, '{"kind":"done"}', ""
        if command == "open":
            self.active = "work"
            return 0, '{"kind":"done","tabId":"work"}', ""
        target = rb.tab_arg(args) or self.active
        return 0, (NOT_LOADED if target == self.active else PAGE), ""


class RbTest(unittest.TestCase):
    def run_rb(self, browser, argv):
        with mock.patch.object(rb, "run", browser), mock.patch.object(rb.time, "sleep"):
            with mock.patch("sys.stdout") as out:
                code = rb.main(argv)
        return code, "".join(c.args[0] for c in out.write.call_args_list)

    def test_open_leaves_the_new_tab_in_the_background(self):
        browser = Browser(active="park")
        self.run_rb(browser, ["open", "https://bitbucket.org/x"])
        self.assertEqual(browser.active, "park")

    def test_read_of_the_active_tab_reparks_and_returns_the_page(self):
        browser = Browser(active="work")
        code, out = self.run_rb(browser, ["read", "tabId=work"])
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["kind"], "page")
        self.assertEqual(browser.active, "park")

    def test_read_without_tab_targets_the_active_tab(self):
        browser = Browser(active="work")
        _, out = self.run_rb(browser, ["read"])
        self.assertEqual(json.loads(out)["kind"], "page")

    def test_a_click_is_sent_once_when_the_app_is_not_serving(self):
        browser = mock.Mock(return_value=(1, "", "No Rovo app is serving the browser API"))
        with mock.patch.object(rb, "run", browser), mock.patch.object(rb.time, "sleep"):
            rb.call(["click", "1", "2", "tabId=work"])
        self.assertEqual(browser.call_count, 1)


if __name__ == "__main__":
    unittest.main()
