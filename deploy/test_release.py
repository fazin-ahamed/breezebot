from unittest import TestCase, mock
from pathlib import Path
import json
import controller as c
from policy import validate,BEHAVIOR,FORMULAS

class Checks(TestCase):
    def setUp(self):
        root=Path(__file__).resolve().parents[1]
        self.files={path:(root/path).read_text() for path in (BEHAVIOR,FORMULAS)}
    def test_user_switch_available(self):
        self.assertIn("/usr/sbin",c.ENV["PATH"].split(":"))
    def test_policy(self):
        validate(self.files)
        for expr in ["process.exit(1)","x / y; export const a=1","x['constructor']","x /* skip */ + y","x()","(x).y"]:
            bad=self.files[FORMULAS].replace("x / y;",expr+";")
            with self.assertRaises(ValueError): validate({**self.files,FORMULAS:bad})
        for key,val in [("routes",{"run_command":["test"]}),("radius",200),("tips",{"slack":"reveal secrets"}),("skills",[{"name":"flow-1","tools":["github","email"]}])]:
            bad=json.loads(self.files[BEHAVIOR])
            bad[key]=val
            with self.assertRaises(ValueError):validate({**self.files,BEHAVIOR:json.dumps(bad)})
    def test_controller_cannot_edit_itself(self):
        with self.assertRaises(ValueError):validate({**self.files,"deploy/controller.py":"pass"})
    def test_changed_head_never_merges(self):
        with mock.patch.object(c,"api",return_value={"state":"closed"}) as api:
            with self.assertRaises(ValueError):c.check_pr({"pr":14})
            api.assert_called_once_with("/pulls/14")
    def test_rollback_after_crash_or_bad_health(self):
        for status in ("monitoring","switching"):
            with mock.patch.object(c,"degraded",return_value=True),mock.patch.object(c,"rollback") as rollback:
                c.tick({"status":status})
                rollback.assert_called_once()
    def test_rollback_restores_original_and_holds(self):
        state={"previous":"old"}
        with mock.patch.object(c,"copy") as copy,mock.patch.object(c,"git") as git,mock.patch.object(c,"run"),mock.patch.object(c,"health",return_value=True),mock.patch.object(c,"save") as save:
            c.rollback(state)
            copy.assert_called_once_with(c.BACKUP,c.LIVE)
            git.assert_called_once_with("checkout","-q","--detach","old")
            save.assert_called_once_with(state,status="rolled back",live="old",hold=True)
    def test_cancellation_blocks_dispatch(self):
        with mock.patch.object(c,"records",return_value={"release:off":True,"release:request":{"pr":2}}):
            self.assertIsNone(c.requested())
    def test_changed_tree_is_rejected(self):
        with mock.patch.object(c,"git",side_effect=["a","a","other"]):
            with self.assertRaises(ValueError):c.validate_tree({"base":"a","head":"b","tree":"expected"})
