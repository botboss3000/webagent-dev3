"""Portable configuration and persistent build admission contract."""
import hashlib
import importlib.util,os,stat,tempfile,threading,time,types,unittest,uuid,json
from pathlib import Path
from unittest.mock import MagicMock,patch
import test_admin_build as fixtures
def module(name,path):
 spec=importlib.util.spec_from_file_location(name,path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
config=module("portable_config",Path(__file__).resolve().parents[1]/"build-service/config.py")
class CandidateModeTests(unittest.TestCase):
    def test_mode_only_rewrite_is_not_a_change_but_executable_bit_is(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        base=release.entries(fixtures.context(extra={"v3/docs/a.md":"same","v3/README.md":"echo"}),validate)
        task=dict(base);task["v3/docs/a.md"]=(0o600,base["v3/docs/a.md"][1])
        _,changed=release.candidate(release.archive(base,validate),release.archive(task,validate),release.archive(base,validate),validate,allow_empty=True)
        self.assertEqual(changed,[])
        task["v3/README.md"]=(base["v3/README.md"][0]|0o111,base["v3/README.md"][1])
        merged,changed=release.candidate(release.archive(base,validate),release.archive(task,validate),release.archive(base,validate),validate,allow_empty=True)
        self.assertEqual(changed,["v3/README.md"])
        self.assertEqual(release.entries(merged,validate)["v3/docs/a.md"],base["v3/docs/a.md"])
    def test_deleting_a_file_live_only_rewrote_the_mode_of_is_not_a_conflict(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        base=release.entries(fixtures.context(extra={"v3/docs/a.md":"same"}),validate)
        live=dict(base);live["v3/docs/a.md"]=(0o600,base["v3/docs/a.md"][1])
        task=dict(base);del task["v3/docs/a.md"]
        merged,changed=release.candidate(release.archive(base,validate),release.archive(task,validate),release.archive(live,validate),validate)
        self.assertEqual(changed,["v3/docs/a.md"])
        self.assertNotIn("v3/docs/a.md",release.entries(merged,validate))

class LineMergeTests(unittest.TestCase):
    def three(self,base_text,task_text,live_text):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        base=release.entries(fixtures.context(extra={"v3/docs/m.md":base_text}),validate)
        task=dict(base);task["v3/docs/m.md"]=(base["v3/docs/m.md"][0],task_text.encode())
        live=dict(base);live["v3/docs/m.md"]=(base["v3/docs/m.md"][0],live_text.encode())
        return release,validate,*(release.archive(x,validate)for x in (base,task,live))
    def test_separate_lines_merge_and_keep_both_sides(self):
        release,validate,base,task,live=self.three("a\nb\nc\nd\ne\n","A\nb\nc\nd\ne\n","a\nb\nc\nd\nE\n")
        merged,changed=release.candidate(base,task,live,validate)
        self.assertEqual(release.entries(merged,validate)["v3/docs/m.md"][1],b"A\nb\nc\nd\nE\n")
        self.assertEqual(changed,["v3/docs/m.md"])
    def test_draft_that_already_holds_live_merges(self):
        release,validate,base,task,live=self.three("a\nb\nc\nd\ne\n","a\nB\nc\nd\nX\n","a\nB\nc\nd\ne\n")
        merged,_=release.candidate(base,task,live,validate)
        self.assertEqual(release.entries(merged,validate)["v3/docs/m.md"][1],b"a\nB\nc\nd\nX\n")
    def test_overlapping_lines_stay_a_conflict_and_rollback_never_merges(self):
        release,validate,base,task,live=self.three("a\nb\nc\n","a\nTASK\nc\n","a\nLIVE\nc\n")
        with self.assertRaises(release.SourceConflict):release.candidate(base,task,live,validate)
        release,validate,base,task,live=self.three("a\nb\nc\nd\ne\n","A\nb\nc\nd\ne\n","a\nb\nc\nd\nE\n")
        with self.assertRaises(release.SourceConflict):release.candidate(base,task,live,validate,merge=False)
    def test_two_tasks_editing_different_sections_of_one_doc_both_land(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        doc="# T\n\n## One\nx\n\n## Two\ny\n\n## Three\nz\n"
        base=release.entries(fixtures.context(extra={"v3/docs/m.md":doc}),validate);mode=base["v3/docs/m.md"][0]
        first=dict(base);first["v3/docs/m.md"]=(mode,doc.replace("x\n","x\nfirst\n").encode())
        second=dict(base);second["v3/docs/m.md"]=(mode,doc.replace("z\n","z\nsecond\n").encode())
        arc=lambda x:release.archive(x,validate)
        live,_=release.candidate(arc(base),arc(first),arc(base),validate)
        live,_=release.candidate(arc(base),arc(second),live,validate)
        text=release.entries(live,validate)["v3/docs/m.md"][1].decode()
        self.assertIn("x\nfirst\n",text);self.assertIn("z\nsecond\n",text)
    def test_same_line_doc_conflict_names_its_lines(self):
        release,validate,base,task,live=self.three("a\nb\nc\nd\n","a\nb\nTASK\nd\n","a\nb\nLIVE\nd\n")
        with self.assertRaises(release.SourceConflict)as caught:release.candidate(base,task,live,validate)
        self.assertEqual([(r["path"],r["base_lines"])for r in caught.exception.conflicts],[("docs/m.md",["3-3"])])
    def code(self,base_text,*drafts):
        """Land each code draft (all from one base) in turn onto the previous result."""
        release=fixtures.host.release;validate=fixtures.host.context_digest;arc=lambda x:release.archive(x,validate)
        base=release.entries(fixtures.context(extra={"v3/src/lib.rs":base_text}),validate);mode=base["v3/src/lib.rs"][0];live=arc(base)
        for text in drafts:
            task=dict(base);task["v3/src/lib.rs"]=(mode,text.encode());live,_=release.candidate(arc(base),arc(task),live,validate)
        return release.entries(live,validate)["v3/src/lib.rs"][1].decode()
    def test_two_code_tasks_editing_different_functions_of_one_file_both_land(self):
        src="fn one() {\n    1\n}\n\nfn two() {\n    2\n}\n\nfn three() {\n    3\n}\n"
        text=self.code(src,src.replace("    1\n","    10\n"),src.replace("    3\n","    30\n"))
        self.assertIn("    10\n",text);self.assertIn("    30\n",text)
    def test_code_edits_a_few_lines_apart_merge_after_lines_shift(self):
        src="".join(f"line{i}\n" for i in range(1,21))
        # Live inserts three lines at the top; the draft's edit at line 10 now sits at line 13.
        live=src.replace("line1\n","line1\nnew-a\nnew-b\nnew-c\n");draft=src.replace("line10\n","LINE10\n")
        text=self.code(src,live,draft)
        self.assertIn("new-c\n",text);self.assertIn("LINE10\n",text);self.assertEqual(text.splitlines().index("LINE10"),12)
    def test_conflict_lines_compares_each_side_once(self):
        """#563 (12-25): the live side was compared again for every edit of the task, 20 s to 2 min after a release."""
        release=fixtures.host.release;value=lambda lines:(0o644,"\n".join(lines).encode())
        base=[str(n)for n in range(40)];task=[n+"t"if int(n)%4==0 else n for n in base];live=[n+"l"if int(n)%8==0 else n for n in base]
        with patch.object(release.difflib,"SequenceMatcher",wraps=release.difflib.SequenceMatcher)as matcher:
            self.assertEqual(["1-1","9-9","17-17","25-25","33-33"],release.conflict_lines(value(base),value(task),value(live)))
        self.assertEqual(2,matcher.call_count)

    def test_merge_keeps_the_executable_setting_the_other_side_changed(self):
        """#683: a draft begun before a release set (or cleared) a file's executable bit undid it with its line edit."""
        release=fixtures.host.release;validate=fixtures.host.context_digest;arc=lambda x:release.archive(x,validate)
        lock=lambda first,last:f'[[package]]\nname = "a"\nversion = "{first}"\n\n[[package]]\nname = "b"\nversion = "{last}"\n'.encode()
        for name,old,mine,theirs in(("v3/src/tool.sh",b"a\nb\nc\nd\n",b"A\nb\nc\nd\n",b"a\nb\nc\nD\n"),
                                    ("v3/Cargo.lock",lock("1.0.0","1.0.0"),lock("1.1.0","1.0.0"),lock("1.0.0","1.1.0"))):
            for off,on in((0o644,0o755),(0o755,0o644)):
                # (draft's mode, live's mode, merged): whichever side changed the bit wins, also when live changed only the bit.
                for ours,live_mode,want in((off,on,on),(on,off,on),(on,on,on),(off,off,off)):
                    for live_text in(theirs,old):
                        base=release.entries(fixtures.context(),validate);base[name]=(off,old)
                        task=dict(base);task[name]=(ours,mine);live=dict(base);live[name]=(live_mode,live_text)
                        merged,_=release.candidate(arc(base),arc(task),arc(live),validate)
                        mode,text=release.entries(merged,validate)[name]
                        with self.subTest(name=name,off=oct(off),ours=oct(ours),live=oct(live_mode),text=live_text is theirs):
                            self.assertEqual(want&0o100,mode&0o100)
                            if live_text is old:self.assertEqual(mine,text)
                            else:self.assertNotIn(text,(mine,theirs))

    def test_same_line_code_conflict_reports_base_lines_and_keeps_the_rest(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        src="fn a() {}\n\nfn b() {}\n\nfn c() {}\n"
        draft=src.replace("b()","task()").replace("c()","kept()")
        with self.assertRaises(release.SourceConflict)as caught:self.code(src,src.replace("b()","live()"),draft)
        self.assertEqual([(r["path"],r["base_lines"])for r in caught.exception.conflicts],[("src/lib.rs",["3-3"])])
        # Only the conflicting line is reported: once the agent takes the live line, the draft's other edit lands.
        text=self.code(src,src.replace("b()","live()"),draft.replace("task()","live()"))
        self.assertIn("fn kept() {}\n",text);self.assertIn("fn live() {}\n",text)
    def test_cargo_lock_merges_as_text_and_overlaps_conflict(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest;arc=lambda x:release.archive(x,validate)
        lock="".join(f'[[package]]\nname = "c{i}"\nversion = "1.0.{i}"\n\n' for i in range(6))
        base=release.entries(fixtures.context(),validate);mode=base["v3/Cargo.lock"][0];base["v3/Cargo.lock"]=(mode,lock.encode())
        task=dict(base);task["v3/Cargo.lock"]=(mode,lock.replace('"1.0.0"','"1.1.0"').encode())
        live=dict(base);live["v3/Cargo.lock"]=(mode,lock.replace('"1.0.5"','"1.1.5"').encode())
        merged,_=release.candidate(arc(base),arc(task),arc(live),validate)
        text=release.entries(merged,validate)["v3/Cargo.lock"][1].decode()
        self.assertIn('"1.1.0"',text);self.assertIn('"1.1.5"',text)
        live["v3/Cargo.lock"]=(mode,lock.replace('"1.0.0"','"2.0.0"').encode())
        with self.assertRaises(release.SourceConflict)as caught:release.candidate(arc(base),arc(task),arc(live),validate)
        self.assertEqual([r["path"]for r in caught.exception.conflicts],["Cargo.lock"])
    def test_cargo_lock_merges_per_package_when_two_drafts_add_crates(self):
        """12-20 root-split-1/2: neighbouring added crates and root dependencies conflict as lines, not as packages."""
        release=fixtures.host.release;validate=fixtures.host.context_digest;arc=lambda x:release.archive(x,validate)
        def lock(*names):
            members=sorted(["anyhow",*names])
            blocks=[f'[[package]]\nname = "{n}"\nversion = "{"1.0.0" if n=="anyhow" else "0.1.0"}"'+("\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"" if n=="anyhow" else "") for n in members]
            root='[[package]]\nname = "webagent-v3"\nversion = "0.1.0"\ndependencies = [\n'+"".join(f' "{n}",\n' for n in members)+"]"
            ordered=sorted(blocks+[root],key=lambda b:b.split('"')[1])
            return ("# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n"+"\n\n".join(ordered)+"\n").encode()
        base=release.entries(fixtures.context(),validate);mode=base["v3/Cargo.lock"][0];base["v3/Cargo.lock"]=(mode,lock())
        task=dict(base);task["v3/Cargo.lock"]=(mode,lock("webagent-one"))
        live=dict(base);live["v3/Cargo.lock"]=(mode,lock("webagent-other"))
        self.assertIsNone(release.merge_lines(base["v3/Cargo.lock"],task["v3/Cargo.lock"],live["v3/Cargo.lock"]))
        merged,_=release.candidate(arc(base),arc(task),arc(live),validate)
        # Exactly the lock Cargo writes with both crates: blocks in Cargo's order, root dependencies sorted.
        self.assertEqual(release.entries(merged,validate)["v3/Cargo.lock"][1],lock("webagent-one","webagent-other"))
        # A one-sided change is taken as is; any other table keeps the lock a conflict.
        self.assertEqual(release.merge_cargo_lock(base["v3/Cargo.lock"],task["v3/Cargo.lock"],base["v3/Cargo.lock"]),task["v3/Cargo.lock"])
        odd=(mode,lock("webagent-other")+b"\n[metadata]\nx = \"y\"\n")
        self.assertIsNone(release.merge_cargo_lock(base["v3/Cargo.lock"],task["v3/Cargo.lock"],odd))
    def test_docs_index_is_never_merged_and_keeps_live(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        base=release.entries(fixtures.context(extra={"v3/docs/index.md":"a\n","v3/docs/m.md":"m\n"}),validate);mode=base["v3/docs/index.md"][0]
        task=dict(base);task["v3/docs/index.md"]=(mode,b"task\n");task["v3/docs/m.md"]=(mode,b"M\n")
        live=dict(base);live["v3/docs/index.md"]=(mode,b"live\n")
        arc=lambda x:release.archive(x,validate)
        merged,_=release.candidate(arc(base),arc(task),arc(live),validate)
        self.assertEqual(release.entries(merged,validate)["v3/docs/index.md"][1],b"live\n")

class DraftRemergeTests(unittest.TestCase):
    """After a release lands, open drafts are re-merged onto it and told about conflicts and overlaps."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    write=_base.write
    publish=_base.publish
    def setUp(self):
        self._base.setUp(self)
        # Docs take no blocking claim, so two open drafts can edit the same file.
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/r.md":"a\nb\nc\nd\ne\n"})
        # The fixture has no board service: record posted notices in memory.
        posted=self.posted=[]
        board=self.broker.scheduler.board
        board.call=lambda note:posted.append(note)
        board.notes=lambda task,limit,archived=False:{"notes":[n for n in posted if n["to_task"]==task]}
    def land(self,item,path):
        job,_=self.publish(item);job["changed_paths"]=["v3/"+path]
        self.broker._remerge_open_drafts(job,item,self.runner.blob)
        return job
    def doc(self,item):
        return (Path(item["workspace_path"])/"docs/r.md").read_text()
    def notes(self,item):
        return [n["text"]for n in self.posted if n["to_task"]==item["task_id"]]
    def test_clean_remerge_updates_the_open_draft_and_its_base(self):
        open_draft=self.begin("remerge-open");released=self.begin("remerge-released")
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        self.land(released,"docs/r.md")
        self.assertEqual(self.doc(open_draft),"A\nb\nc\nd\nE\n")
        base=self.broker.scheduler_entries((Path(open_draft["workspace_path"]).parent/"baseline.tar").read_bytes())
        self.assertEqual(base["v3/docs/r.md"][1],b"a\nb\nc\nd\nE\n")
        self.assertFalse(any("same lines"in t for t in self.notes(open_draft)))
    def test_a_draft_already_on_this_source_keeps_its_folder(self):
        """#452: release-slots, already rebased, had its folder swapped anyway after a release; a check reading it in
        the gap failed with "No such file". A re-merge that changes nothing now leaves the folder in place."""
        open_draft=self.begin("unchanged-open");released=self.begin("unchanged-released")
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job=self.land(released,"docs/r.md")                              # a real merge: the folder is swapped once
        tree=Path(open_draft["workspace_path"]).parent
        before=(tree.stat().st_ino,(tree/"v3/docs/r.md").stat().st_ino,(tree/"baseline.tar").read_bytes())
        self.broker._remerge_open_drafts(job,released,self.runner.blob)   # the same release again: nothing to merge
        self.assertEqual(before,(tree.stat().st_ino,(tree/"v3/docs/r.md").stat().st_ino,(tree/"baseline.tar").read_bytes()))
        self.assertEqual(self.doc(open_draft),"A\nb\nc\nd\nE\n")
        self.assertFalse((tree.parent/(tree.name+".premerge")).exists())
    def test_a_read_during_a_real_folder_swap_is_read_again(self):
        """#452 / Night R PES-2: a swap mid-read raises nothing (a mixed read); the folder's inode shows it, so the read is
        done again and returns the swapped tree. A real error with the folder unchanged is raised at once."""
        host=fixtures.host;draft=self.begin("swap-read-open");self.write(draft,"docs/r.md","old\n")
        tree=Path(draft["workspace_path"]).parent;staged=tree.parent/(tree.name+".remerge")
        host.shutil.copytree(tree,staged)
        for path in staged.rglob("*"):                                   # every file differs, so a mixed read shows
            if path.is_file() and not path.name.endswith(".tar"):path.write_bytes(path.read_bytes()+b"\n")
        (staged/"v3/docs/r.md").write_text("new\n")
        original=Path.read_bytes;swapped=[]
        def read_bytes(path):
            data=original(path)
            if not swapped:swapped.append(host.Broker._install_draft_base(tree,staged))  # the re-merge's two renames
            return data
        with patch.object(Path,"read_bytes",read_bytes):
            blob=host.swap_safe_snapshot(tree,host.TASK_CONTEXT,pause=0)
        self.assertEqual(1,len(swapped))
        self.assertEqual(b"new\n",host.release.entries(blob,host.context_digest)["v3/docs/r.md"][1])
        self.assertEqual(host.release.snapshot(tree,host.TASK_CONTEXT,host.context_digest),blob)
        calls=[]
        def broken(*args,**kwargs):
            calls.append(1);raise ValueError("source workspace special file forbidden")
        with patch.object(host.release,"snapshot",side_effect=broken),self.assertRaises(ValueError):
            host.swap_safe_snapshot(tree,host.TASK_CONTEXT,pause=0)
        self.assertEqual(1,len(calls))                                   # not retried: the folder did not move
    def test_an_edit_racing_an_unchanged_remerge_is_never_carried(self):
        """Night R PES-1: an apply between the unlocked compare and the lock must not be recorded as checked."""
        open_draft=self.begin("race-unchanged-open");released=self.begin("race-unchanged-released")
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job=self.land(released,"docs/r.md");item=self.stored(open_draft)
        carried=dict(item.get("checks_carried")or{})
        host=fixtures.host;original=host.Broker._remerge_unchanged
        def racing(broker,*args,**kwargs):
            result=original(broker,*args,**kwargs);self.write(open_draft,"docs/r.md","A\nB\nc\nd\nE\n");return result
        with patch.object(host.Broker,"_remerge_unchanged",racing):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
        self.assertEqual(carried,item.get("checks_carried")or{})         # nothing new carried
        self.assertNotEqual((item.get("checks_carried")or{}).get("inputs_sha256"),self.digest(open_draft))
    def test_an_edit_right_after_the_swap_is_not_carried_as_checked(self):
        """Night R PES-4: the carried digest is the swapped tree's, not a later read that may include a new apply."""
        open_draft=self.begin("post-swap-open");released=self.begin("post-swap-released")
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md"]
        host=fixtures.host;original=host.Broker._install_draft_base;digests={}
        def swap(tree,staged):
            previous=original(tree,staged)
            digests["swapped"]=host.context_digest(host.release.snapshot(tree,host.TASK_CONTEXT,host.context_digest))[0]
            (tree/"v3/docs/r.md").write_text("edited after the swap\n")
            return previous
        with patch.object(host.Broker,"_install_draft_base",staticmethod(swap)):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
        carried=self.stored(open_draft).get("checks_carried")or{}
        self.assertTrue(carried)
        self.assertEqual(digests["swapped"],carried["inputs_sha256"])
        self.assertNotEqual(self.digest(open_draft),carried["inputs_sha256"])
    def test_same_line_conflict_keeps_the_draft_and_posts_one_notice(self):
        open_draft=self.begin("conflict-open");released=self.begin("conflict-released")
        self.write(open_draft,"docs/r.md","a\nOPEN\nc\nd\ne\n");self.write(released,"docs/r.md","a\nLIVE\nc\nd\ne\n")
        job=self.land(released,"docs/r.md");self.broker._remerge_open_drafts(job,released,self.runner.blob)
        self.assertEqual(self.doc(open_draft),"a\nOPEN\nc\nd\ne\n")
        conflicts=[t for t in self.notes(open_draft)if"same lines"in t]
        self.assertEqual(len(conflicts),1);self.assertIn("docs/r.md lines 2-2",conflicts[0]);self.assertIn("conflict-released",conflicts[0])
    def test_a_rebase_during_a_remerge_never_shares_its_folders(self):
        """#719: both built the new draft in .remerge, so the rebase failed with Errno 39 (Directory not empty)."""
        draft=self.begin("share-open");released=self.begin("share-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md"]
        item=self.stored(draft);stage=self.broker._stage_draft_base;seen={}
        def staging(*args,**kwargs):
            built=stage(*args,**kwargs)
            if "reply" not in seen:
                seen["reply"]=None
                with self.broker.lock:seen["reply"]=self.broker.rebase_draft(item)
                seen["kept"]=built.exists()
            return built
        with patch.object(self.broker,"_stage_draft_base",side_effect=staging):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
        self.assertEqual("rebased",seen["reply"]["status"])
        self.assertTrue(seen["kept"])                                    # the rebase left the re-merge's folder alone
        self.assertEqual(self.doc(draft),"A\nb\nc\nd\nE\n")
        tree=Path(draft["workspace_path"]).parent
        self.assertEqual([],[p.name for p in tree.parent.glob(tree.name+".*")])
    def test_a_remerge_removes_the_old_draft_under_a_name_no_rebase_uses(self):
        draft=self.begin("spare-open");released=self.begin("spare-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md"]
        host=fixtures.host;tree=Path(draft["workspace_path"]).parent;remove=host.shutil.rmtree;unlocked=[]
        def removing(path,*args,**kwargs):
            if str(path).startswith(str(tree)) and not self.broker.lock._lock._is_owned():unlocked.append(Path(path).name)
            return remove(path,*args,**kwargs)
        with patch.object(host.shutil,"rmtree",side_effect=removing):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
        self.assertEqual(self.doc(draft),"A\nb\nc\nd\nE\n")
        self.assertEqual(1,len(unlocked));self.assertIn(".ahead-",unlocked[0])
    def racing_remerge(self,released,during):
        """Release released, then re-merge with `during` run after the unlocked merge and before the locked swap."""
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md"]
        host=fixtures.host;original=host.release.candidate
        def merge(*args,**kwargs):
            result=original(*args,**kwargs);during();return result
        with patch.object(host.release,"candidate",side_effect=merge):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
    def test_a_finish_sealing_the_draft_during_the_merge_keeps_what_it_submitted(self):
        """A finish that seals the draft while the unlocked merge runs: the swap is skipped, the draft stays as sealed."""
        sealed=self.begin("race-sealed");released=self.begin("race-released")
        self.write(sealed,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        submitted=self.digest(sealed);item=self.stored(sealed)
        def finish():
            self.broker.jobs["race-sealed-job"]={"job_id":"race-sealed-job","status":"queued"}
            item.update(status="closed",job_id="race-sealed-job")
        self.racing_remerge(released,finish)
        self.assertEqual(self.digest(sealed),submitted)
        self.assertEqual(self.doc(sealed),"A\nb\nc\nd\ne\n")
        self.assertNotIn("checks_carried",item)
    def test_a_finish_during_the_draft_swap_seals_the_tree_that_stays(self):
        """12-20 broker-stack-dump: a finish (which snapshots and seals under the broker lock) ran while another release's
        closeout was extracting a re-merged draft unlocked; it sealed the old tree, the swap then replaced it, and the sealed
        task's closeout refused: "Source generation changed after submission". The swap now holds the lock, so a finish
        waits for it and seals the tree that stays."""
        import threading
        sealed=self.begin("swap-sealed");released=self.begin("swap-released")
        self.write(sealed,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md"]
        item=self.stored(sealed);seal={}
        def finish():
            with self.broker.lock:
                seal["digest"]=self.digest(sealed)
                self.broker.jobs["swap-sealed-job"]={"job_id":"swap-sealed-job","status":"queued"}
                item.update(status="closed",job_id="swap-sealed-job")
        host=fixtures.host;original=host.release.extract;finisher=threading.Thread(target=finish)
        def extract(*args,**kwargs):
            finisher.start();finisher.join(0.5)  # an unlocked swap lets the finish run now, mid-extraction
            return original(*args,**kwargs)
        with patch.object(host.release,"extract",side_effect=extract):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
        finisher.join(5)
        self.assertFalse(finisher.is_alive())
        self.assertEqual(seal["digest"],self.digest(sealed))  # what closeout compares: sealed == tree on disk
    def test_only_the_re_check_and_swap_hold_the_broker_lock_and_the_hold_is_logged(self):
        """Broker speed 2 review: the merged tree is built unlocked; the lock covers the stat re-check and two renames."""
        draft=self.begin("hold-open");released=self.begin("hold-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md"]
        host=fixtures.host;owned=lambda:self.broker.lock._lock._is_owned();seen={}
        stage,still=self.broker._stage_draft_base,self.broker._remerge_still_open
        def staging(*args,**kwargs):
            seen.setdefault("stage",owned());return stage(*args,**kwargs)
        def rechecking(*args,**kwargs):
            seen.setdefault("recheck",[]).append(owned());return still(*args,**kwargs)
        logged=[]
        with patch.object(self.broker,"_stage_draft_base",side_effect=staging),\
             patch.object(self.broker,"_remerge_still_open",side_effect=rechecking),\
             patch.object(host,"broker_log",side_effect=logged.append):
            self.broker._remerge_open_drafts(job,released,self.runner.blob)
        self.assertEqual(self.doc(draft),"A\nb\nc\nd\nE\n")
        self.assertIs(seen["stage"],False)
        self.assertEqual(seen["recheck"],[False,True])  # once unlocked before staging, once inside the hold
        hold=[line for line in logged if "longest hold" in line]
        self.assertEqual(len(hold),1);self.assertIn("1 draft(s) re-checked",hold[0])
        print("\n  "+hold[0])
    def test_a_draft_edited_during_the_merge_is_not_overwritten(self):
        edited=self.begin("race-edited");released=self.begin("race-edit-release")
        self.write(edited,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        path=Path(edited["workspace_path"])/"docs/r.md"
        self.racing_remerge(released,lambda:path.write_text("A\nB\nc\nd\ne\n"))
        self.assertEqual(self.doc(edited),"A\nB\nc\nd\ne\n")
        self.assertNotIn("checks_carried",self.stored(edited))
    def test_two_open_drafts_on_one_file_each_get_an_overlap_notice(self):
        first=self.begin("overlap-first");second=self.begin("overlap-second");other=self.begin("overlap-release")
        self.write(first,"docs/r.md","A\nb\nc\nd\ne\n");self.write(second,"docs/r.md","a\nb\nc\nd\nE\n")
        self.write(other,"docs/other.md","x\n")
        self.land(other,"docs/other.md")
        self.assertTrue(any("overlap-second also changes docs/r.md"in t for t in self.notes(first)))
        self.assertTrue(any("overlap-first also changes docs/r.md"in t for t in self.notes(second)))
    def digest(self,item):
        host=fixtures.host
        return host.context_digest(host.release.snapshot(Path(item["workspace_path"]).parent,host.TASK_CONTEXT,host.context_digest))[0]
    def stored(self,item):
        return next(w for w in self.broker.work.values()if w.get("task_id")==item["task_id"])
    def test_independent_remerge_keeps_earlier_checks_for_finish(self):
        open_draft=self.begin("carry-open");released=self.begin("carry-released")
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        before=self.digest(open_draft)
        self.land(released,"docs/r.md")
        after=self.digest(open_draft);item=self.stored(open_draft)
        self.assertNotEqual(before,after)
        self.assertEqual(item["checks_carried"]["from_inputs_sha256"],before)
        # finish --if-checked accepts a check on the pre-merge inputs, and only for the merged inputs.
        self.assertEqual(fixtures.host.checked_digests(item,after),{after,before})
        self.assertEqual(fixtures.host.checked_digests(item,"f"*64),{"f"*64})
        self.assertFalse(any("no longer count"in t for t in self.notes(open_draft)))
    def test_a_check_before_a_docs_edit_survives_an_independent_remerge(self):
        """#1018: check, docs edit, then another release lands: only docs pages differ from what the check ran on."""
        host=fixtures.host;snapshot=lambda item:host.release.snapshot(Path(item["workspace_path"]).parent,host.TASK_CONTEXT,host.context_digest)
        open_draft=self.begin("docs-carry-open");released=self.begin("docs-carry-released")
        check={"check_task":"test","inputs_sha256":self.digest(open_draft),"code_sha256":host.code_digest(snapshot(open_draft))}
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/r.md","a\nb\nc\nd\nE\n")
        # A released file no Rust check reads, so the merged draft's code digest differs from the check's.
        self.write(released,"config/x.json","{}\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md","v3/config/x.json"]
        self.broker._remerge_open_drafts(job,released,self.runner.blob)
        item=self.stored(open_draft);counts=lambda:host.check_counts(check,item,self.digest(open_draft),snapshot(open_draft))
        self.assertNotEqual(check["code_sha256"],host.code_digest(snapshot(open_draft)))
        self.assertTrue(counts())
        self.write(open_draft,"docs/r.md","A\nB\nc\nd\nE\n");self.assertTrue(counts())
        self.write(open_draft,"src/open_extra.rs","fn open() {}\n");self.assertFalse(counts())
    def test_dependent_remerge_drops_earlier_checks_and_names_the_crates(self):
        open_draft=self.begin("recheck-open");released=self.begin("recheck-released")
        self.write(open_draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(open_draft,"src/open_extra.rs","fn open() {}\n")
        self.write(released,"docs/r.md","a\nb\nc\nd\nE\n");self.write(released,"src/released_extra.rs","fn released() {}\n")
        job,_=self.publish(released);job["changed_paths"]=["v3/docs/r.md","v3/src/released_extra.rs"]
        self.broker._remerge_open_drafts(job,released,self.runner.blob)
        # A crate change drops the Rust checks but keeps ui_test, which no crate path reaches.
        carried=self.stored(open_draft)["checks_carried"]
        self.assertEqual(carried["kinds"],["ui_test"])
        current=carried["inputs_sha256"]
        self.assertEqual(fixtures.host.checked_digests(self.stored(open_draft),current,"test"),{current})
        self.assertIn(carried["from_inputs_sha256"],fixtures.host.checked_digests(self.stored(open_draft),current,"ui_test"))
        notes=[t for t in self.notes(open_draft)if"no longer count"in t]
        self.assertEqual(len(notes),1);self.assertIn("workspace root",notes[0]);self.assertIn("check=crate",notes[0])
    def rebase(self,item):
        from unittest import mock
        with mock.patch.object(self.broker,"_current_release_blob",return_value=self.runner.blob):
            return self.broker.rebase_draft(self.stored(item))
    def test_rebase_moves_an_untouched_draft_onto_current_source(self):
        """take_over and reopen rebase a draft even when the release changed none of its files."""
        draft=self.begin("rebase-open");released=self.begin("rebase-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/other.md","x\n")
        self.land(released,"docs/other.md")
        self.assertFalse((Path(draft["workspace_path"])/"docs/other.md").exists())
        result=self.rebase(draft)
        self.assertEqual(result["status"],"rebased")
        self.assertEqual((Path(self.stored(draft)["workspace_path"])/"docs/other.md").read_text(),"x\n")
        self.assertEqual(self.doc(draft),"A\nb\nc\nd\ne\n")
        self.assertIn("stale",self.stored(draft)["rebased"]["check_evidence"])
        self.assertEqual(self.rebase(draft)["status"],"current")
    def test_rebase_keeps_a_current_draft_when_a_live_file_differs_in_the_checkout(self):
        """A live config file edited in place makes checkout and release snapshot differ; the
        draft is still current, so take_over and reopen must not move its inputs digest."""
        from unittest import mock
        live_files=json.dumps({"version":1,"files":["config/live.json"]})
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/r.md":"a\nb\nc\nd\ne\n",
                                                 "v3/live-files.json":live_files,"v3/config/live.json":"{}\n"})
        checkout=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/r.md":"a\nb\nc\nd\ne\n",
                                         "v3/live-files.json":live_files,"v3/config/live.json":"{\"edited\": true}\n"})
        draft=self.begin("rebase-live-file");released=self.begin("rebase-live-file-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/other.md","x\n")
        self.land(released,"docs/other.md")
        with mock.patch.object(self.broker,"_checkout_live",return_value=checkout):
            self.assertEqual(self.rebase(draft)["status"],"rebased")
            before=self.digest(draft)
            self.assertEqual(self.rebase(draft)["status"],"current")
            self.assertEqual(self.rebase(draft)["status"],"current")
        self.assertEqual(before,self.digest(draft))
    def test_rebase_misfit_names_the_file_and_keeps_the_draft(self):
        draft=self.begin("rebase-misfit");released=self.begin("rebase-misfit-released")
        self.write(draft,"docs/r.md","a\nOPEN\nc\nd\ne\n");self.write(released,"docs/r.md","a\nLIVE\nc\nd\ne\n")
        self.publish(released)
        result=self.rebase(draft)
        self.assertEqual(result["status"],"conflict");self.assertEqual(result["files"],["docs/r.md"])
        self.assertIn("docs/r.md",result["message"])
        self.assertEqual(self.doc(draft),"a\nOPEN\nc\nd\ne\n")
    def take_over(self,item):
        from unittest import mock
        with mock.patch.object(self.broker,"_current_release_blob",return_value=self.runner.blob):
            return self.call("build_work",{"action":"take_over","task_id":item["task_id"],"reason":"fixture takeover"})
    def reopen(self,item):
        from unittest import mock
        self.stored(item)["job_id"]="failed-job";value=self.broker.scheduler.store.get(item["key"])
        with mock.patch.object(self.broker,"_current_release_blob",return_value=self.runner.blob),\
                mock.patch.object(type(self.broker.scheduler),"failed_release",return_value=True):
            return self.call("build_work",{"action":"reopen","task_id":item["task_id"],"expected_revision":value["revision"],
                                           "expected_epoch":value["epoch"],"request_id":"reopen-"+item["task_id"]})
    # One release per test: the fixture publication commits once per test checkout.
    def clean_rebase(self,act):
        draft=self.begin("act-open");released=self.begin("act-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/other.md","x\n")
        self.publish(released)
        result=act(draft)
        self.assertEqual(result["rebase"]["status"],"rebased")
        self.assertEqual((Path(self.stored(draft)["workspace_path"])/"docs/other.md").read_text(),"x\n")
        self.assertEqual(self.doc(draft),"A\nb\nc\nd\ne\n")
    def misfit(self,act):
        draft=self.begin("act-misfit");released=self.begin("act-misfit-released")
        self.write(draft,"docs/r.md","a\nOPEN\nc\nd\ne\n");self.write(released,"docs/r.md","a\nLIVE\nc\nd\ne\n")
        self.publish(released)
        result=act(draft)
        self.assertEqual(result["rebase"]["status"],"conflict");self.assertEqual(result["rebase"]["files"],["docs/r.md"])
        self.assertEqual(self.doc(draft),"a\nOPEN\nc\nd\ne\n")
    def test_take_over_reports_a_clean_rebase(self):
        self.clean_rebase(self.take_over)
    def test_reopen_reports_a_clean_rebase(self):
        self.clean_rebase(self.reopen)
    def test_take_over_names_a_conflicting_file_and_keeps_the_draft(self):
        self.misfit(self.take_over)
    def test_reopen_names_a_conflicting_file_and_keeps_the_draft(self):
        self.misfit(self.reopen)
    def rebase_action(self,item,**groups):
        from unittest import mock
        value=self.broker.scheduler.store.get(item["key"])
        with mock.patch.object(self.broker,"_current_release_blob",return_value=self.runner.blob):
            return self.call("build_work",{"action":"rebase","task_id":item["task_id"],"expected_revision":value["revision"],
                                           "expected_epoch":value["epoch"],"request_id":"rebase-"+hashlib.sha256(str(sorted(groups.items())).encode()).hexdigest()[:16],**groups})
    def conflicted(self,label,draft_text):
        draft=self.begin(label);released=self.begin(label+"-released")
        self.write(draft,"docs/r.md",draft_text);self.write(released,"docs/r.md","a\nLIVE\nc\nd\ne\n")
        self.publish(released)
        self.assertEqual(self.rebase(draft)["status"],"conflict")
        return draft
    def test_rebase_action_keep_draft_settles_a_file_already_holding_live_plus_change(self):
        draft=self.conflicted("keep-draft","a\nLIVE OPEN\nc\nd\ne\n")
        result=self.rebase_action(draft,keep_draft=["docs/r.md"])
        self.assertEqual(result["status"],"rebased")
        self.assertEqual(self.doc(draft),"a\nLIVE OPEN\nc\nd\ne\n")
        self.assertEqual(self.rebase(draft)["status"],"current")
    def test_rebase_action_keep_draft_keeps_the_executable_setting_live_changed(self):
        """#683: keep_draft made live's text the base, so the draft's older mode looked like its own change."""
        draft=self.begin("keep-mode");released=self.begin("keep-mode-released")
        path=lambda item:Path(self.stored(item)["workspace_path"])/"docs/r.md"
        self.write(draft,"docs/r.md","a\nLIVE OPEN\nc\nd\ne\n");self.write(released,"docs/r.md","a\nLIVE\nc\nd\ne\n")
        path(released).chmod(0o755);self.assertFalse(path(draft).stat().st_mode&0o100)
        self.publish(released)
        self.assertEqual(self.rebase_action(draft,keep_draft=["docs/r.md"])["status"],"rebased")
        self.assertEqual(self.doc(draft),"a\nLIVE OPEN\nc\nd\ne\n");self.assertTrue(path(draft).stat().st_mode&0o100)
    def test_rebase_action_take_live_restarts_the_file_from_current_source(self):
        draft=self.conflicted("take-live","a\nOPEN\nc\nd\ne\n")
        self.assertEqual(self.rebase_action(draft,take_live=["docs/r.md"])["status"],"rebased")
        self.assertEqual(self.doc(draft),"a\nLIVE\nc\nd\ne\n")
    def test_rebase_action_revert_drops_one_file_and_keeps_the_rest(self):
        draft=self.begin("revert-one")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(draft,"docs/extra.md","x\n")
        self.assertEqual(self.rebase_action(draft,revert=["docs/extra.md"])["status"],"rebased")
        root=Path(self.stored(draft)["workspace_path"])
        self.assertFalse((root/"docs/extra.md").exists());self.assertEqual(self.doc(draft),"A\nb\nc\nd\ne\n")
    def test_rebase_action_refuses_unknown_and_repeated_paths(self):
        draft=self.begin("rebase-refuse");self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n")
        self.assertEqual(self.rebase_action(draft,revert=["docs/none.md"])["status"],"refused")
        with self.assertRaises(Exception):
            self.rebase_action(draft,revert=["docs/r.md"],take_live=["docs/r.md"])

class PendingRecordTests(unittest.TestCase):
    """#409: a rebase fault or restart never leaves its journal record pending with nothing naming it."""
    _base=DraftRemergeTests._base;_d=DraftRemergeTests
    setUp=_d.setUp;tearDown=_d.tearDown;call=_d.call;begin=_d.begin;write=_d.write;publish=_d.publish;land=_d.land;doc=_d.doc
    def stored(self,item):return self.broker.work[item["key"]]
    def moved(self,label):
        draft=self.begin(label);released=self.begin(label+"-released")
        self.write(draft,"docs/r.md","A\nb\nc\nd\ne\n");self.write(released,"docs/other.md","x\n")
        self.land(released,"docs/other.md");return draft
    def rebase(self,item,rid):
        from unittest import mock
        value=self.broker.scheduler.store.get(item["key"])
        with mock.patch.object(self.broker,"_current_release_blob",return_value=self.runner.blob):
            return self.call("build_work",{"action":"rebase","task_id":item["task_id"],"expected_revision":value["revision"],
                                           "expected_epoch":value["epoch"],"request_id":rid})
    def record(self,item,rid):
        scheduler=self.broker.scheduler
        return json.loads(scheduler.journal_path(scheduler.owner(self.trusted,self.workspace),rid,item["key"]).read_text())
    def test_a_failed_old_tree_cleanup_still_records_done_and_saves_the_base(self):
        draft=self.moved("cleanup-fails");real=fixtures.host.shutil.rmtree
        def rmtree(path,*a,**k):
            if str(path).endswith(".premerge"):raise OSError("busy")
            return real(path,*a,**k)
        with patch.object(fixtures.host.shutil,"rmtree",rmtree):result=self.rebase(draft,"cleanup-fails-1")
        self.assertEqual(result["status"],"rebased")
        self.assertEqual(self.record(draft,"cleanup-fails-1")["state"],"done")
        self.assertEqual(self.stored(draft)["base_inputs_sha256"],result["rebased_onto"])
        self.assertNotIn("rebase_pending",self.stored(draft))
        self.assertEqual(self.rebase(draft,"cleanup-fails-2")["status"],"current")
    def test_a_fault_before_the_swap_records_failed_and_a_replay_runs_it(self):
        draft=self.moved("stage-fails")
        with patch.object(type(self.broker),"_stage_draft_base",side_effect=RuntimeError("disk")):
            with self.assertRaises(RuntimeError):self.rebase(draft,"stage-fails-1")
        record=self.record(draft,"stage-fails-1")
        self.assertEqual(record["state"],"failed");self.assertIn("RuntimeError",record["error"])
        self.assertNotIn("rebase_pending",self.stored(draft));self.assertIsNone(self.broker.scheduler.pending(draft["key"]))
        self.assertEqual(self.rebase(draft,"stage-fails-1")["status"],"rebased")
        self.assertEqual(self.record(draft,"stage-fails-1")["state"],"done")
        self.assertEqual(self.doc(draft),"A\nb\nc\nd\ne\n")
    def test_a_restart_between_swap_and_record_is_reconciled_at_startup(self):
        draft=self.moved("restart-swap")
        with patch.object(type(self.broker),"finish_rebase",side_effect=KeyboardInterrupt):  # the process stops here
            with self.assertRaises(KeyboardInterrupt):self.rebase(draft,"restart-swap-1")
        scheduler=self.broker.scheduler;tree=Path(self.stored(draft)["workspace_path"]).parent
        self.assertEqual(self.record(draft,"restart-swap-1")["state"],"pending")
        self.assertTrue((tree.parent/(tree.name+".premerge")).exists())
        with self.assertRaisesRegex(ValueError,"restart-swap-1.*rebase.*Replay the same request"):self.rebase(draft,"restart-swap-2")
        scheduler.journal_rescan()
        dry=scheduler.reconcile_pending(dry_run=True)
        self.assertEqual([(r["request_id"],r["decision"])for r in dry],[("restart-swap-1","done: swapped; work item finished")])
        self.assertEqual(self.record(draft,"restart-swap-1")["state"],"pending")  # a dry run changes nothing
        self.assertEqual(self.call("build_work",{"action":"pending_requests"})["pending"],dry)
        onto=self.stored(draft)["rebase_pending"]["onto"]
        scheduler.reconcile_pending()
        self.assertEqual(self.record(draft,"restart-swap-1")["state"],"done")
        self.assertEqual(self.stored(draft)["base_inputs_sha256"],onto)
        self.assertFalse((tree.parent/(tree.name+".premerge")).exists())
        self.assertEqual(self.rebase(draft,"restart-swap-1")["rebased_onto"],onto)  # the replay returns the result
        self.assertEqual(self.rebase(draft,"restart-swap-3")["status"],"current")
    def test_startup_keeps_an_unknown_store_action_pending_and_the_refusal_names_it(self):
        scheduler=self.broker.scheduler;item=self.begin("store-unknown");owner=scheduler.owner(self.trusted,self.workspace)
        value=scheduler.store.get(item["key"])
        args={"action":"reserve","task_id":item["task_id"],"request_id":"store-unknown-1","paths":["README.md"],
              "expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        digest=hashlib.sha256(fixtures.host.scheduler_module.ownership.canonical([owner,args]).encode()).hexdigest()
        scheduler.write_record(scheduler.journal_path(owner,"store-unknown-1",item["key"]),{"digest":digest,"state":"pending",
            "action":"reserve","request_id":"store-unknown-1","task_key":item["key"],"value":value,"previous_job":None})
        self.assertEqual(scheduler.reconcile_pending(),[])  # no trusted index yet: deferred, never a full read
        scheduler.journal_rescan()  # out of the lock: fills the index, then runs the deferred reconcile
        self.assertEqual([r["decision"]for r in scheduler.reconcile_pending()],["pending: no store receipt"])
        with self.assertRaisesRegex(ValueError,"request_id store-unknown-1 \\(reserve, pending"):
            self.call("build_work",{**args,"request_id":"store-unknown-2"})
        self.call("build_work",args)  # the replay settles it
        self.assertEqual(self.record(item,"store-unknown-1")["state"],"done")

    def test_a_leftover_old_tree_of_a_finished_swap_is_removed_so_a_later_interruption_is_not_done(self):
        draft=self.moved("leftover");real=fixtures.host.shutil.rmtree
        def rmtree(path,*a,**k):
            if str(path).endswith(".premerge"):raise OSError("busy")
            return real(path,*a,**k)
        with patch.object(fixtures.host.shutil,"rmtree",rmtree):self.rebase(draft,"leftover-1")
        tree=Path(self.stored(draft)["workspace_path"]).parent;previous=tree.parent/(tree.name+".premerge")
        self.assertTrue(previous.exists())
        other=self.begin("leftover-more");self.write(other,"docs/more.md","y\n");self.write(other,"README.md","second release\n")
        self.land(other,"docs/more.md")
        seen=[]
        def stage(*a,**k):  # the process is killed while staging B: what would startup decide?
            seen.append((previous.exists(),self.broker.scheduler.settle_pending(
                {"action":"rebase","request_id":"leftover-2","task_key":draft["key"],"marker_first":True},dry_run=True)[0]))
            raise RuntimeError("killed")
        with patch.object(type(self.broker),"_stage_draft_base",side_effect=stage):
            with self.assertRaises(RuntimeError):self.rebase(draft,"leftover-2")
        # The last call is the one under the lock; the one before the lock runs while no rebase is recorded yet (#563).
        self.assertEqual(seen[-1][0],False);self.assertTrue(seen[-1][1].startswith("interrupted"),seen)
    def test_a_leftover_of_a_finished_rebase_goes_even_after_a_remerge_moved_the_base(self):
        """Review 12-23: a clean re-merge resets base_inputs_sha256, so a leftover its own cleanup could not remove no
        longer matched rebased_onto and every later rebase was refused; with nothing unsettled (no marker, no other
        pending record) it is removed."""
        draft=self.moved("leftover-remerged");self.rebase(draft,"leftover-remerged-1")
        tree=Path(self.stored(draft)["workspace_path"]).parent;previous=tree.parent/(tree.name+".premerge")
        other=self.begin("leftover-remerged-more");self.write(other,"docs/r.md","a\nb\nc\nd\nE\n")
        self.write(other,"README.md","remerge release\n");self.land(other,"docs/r.md")
        previous.mkdir()  # what the finished rebase's own cleanup could not remove
        self.assertNotEqual(self.stored(draft)["rebased"]["rebased_onto"],self.stored(draft)["base_inputs_sha256"])
        third=self.begin("leftover-remerged-third");self.write(third,"docs/third.md","z\n")
        self.write(third,"README.md","third release\n");self.land(third,"docs/third.md")  # the draft now needs a rebase
        self.assertEqual(self.rebase(draft,"leftover-remerged-2")["status"],"rebased")
        self.assertFalse(previous.exists())
    def test_a_replay_of_an_older_brokers_rebase_keeps_the_leftover_and_is_refused(self):
        """Review 12-23: that broker swapped before saving, so the .premerge may be the only unswapped copy; a replay
        under its request_id (no marker_first on the record) must not count as settled."""
        draft=self.moved("old-replay");self.rebase(draft,"old-replay-1")
        tree=Path(self.stored(draft)["workspace_path"]).parent;previous=tree.parent/(tree.name+".premerge");previous.mkdir()
        third=self.begin("old-replay-third");self.write(third,"docs/third.md","z\n")
        self.write(third,"README.md","third release\n");self.land(third,"docs/third.md")
        scheduler=self.broker.scheduler;owner=scheduler.owner(self.trusted,self.workspace);value=scheduler.store.get(draft["key"])
        args={"action":"rebase","task_id":draft["task_id"],"expected_revision":value["revision"],"expected_epoch":value["epoch"],
              "request_id":"old-replay-2"}
        digest=hashlib.sha256(fixtures.host.scheduler_module.ownership.canonical([owner,args]).encode()).hexdigest()
        scheduler.write_record(scheduler.journal_path(owner,"old-replay-2",draft["key"]),{"digest":digest,"state":"pending",
            "action":"rebase","request_id":"old-replay-2","task_key":draft["key"],"value":value,"previous_job":None})
        with self.assertRaisesRegex(ValueError,"cannot confirm finished"):self.rebase(draft,"old-replay-2")
        self.assertTrue(previous.exists())
    def test_an_older_brokers_cut_off_rebase_with_no_marker_stays_pending(self):
        """Review 12-23: the older broker swapped before saving the task, so no marker and no folders do not prove
        nothing was swapped; only a record this broker wrote (marker_first) is safe to replay."""
        draft=self.moved("old-broker");scheduler=self.broker.scheduler
        old={"action":"rebase","request_id":"old-broker-1","task_key":draft["key"]}
        self.assertTrue(scheduler.settle_pending(old,dry_run=True)[0].startswith("pending: written by an older broker"))
        self.assertIsNone(scheduler.settle_pending(old,dry_run=True)[1])
        self.assertTrue(scheduler.settle_pending({**old,"marker_first":True},dry_run=True)[0].startswith("interrupted"))
    def test_a_new_rebase_record_carries_marker_first(self):
        draft=self.moved("marker-first");self.rebase(draft,"marker-first-1")
        self.assertIs(self.record(draft,"marker-first-1").get("marker_first"),True)
    def test_the_deferred_reconcile_removes_the_old_tree_after_the_lock(self):
        draft=self.moved("drop-unlocked")
        with patch.object(type(self.broker),"finish_rebase",side_effect=KeyboardInterrupt):
            with self.assertRaises(KeyboardInterrupt):self.rebase(draft,"drop-unlocked-1")
        scheduler=self.broker.scheduler;tree=Path(self.stored(draft)["workspace_path"]).parent
        seen=[];real=fixtures.host.shutil.rmtree
        def rmtree(path,*a,**k):
            if str(path).endswith(".premerge"):seen.append(self.broker.lock._lock._is_owned())
            return real(path,*a,**k)
        scheduler.reconcile_due=True
        with patch.object(fixtures.host.shutil,"rmtree",rmtree):scheduler.journal_rescan()
        self.assertEqual(self.record(draft,"drop-unlocked-1")["state"],"done")
        self.assertEqual(seen,[False]);self.assertFalse((tree.parent/(tree.name+".premerge")).exists())
    def test_a_restart_with_no_index_closes_an_interrupted_heartbeat(self):
        scheduler=self.broker.scheduler;item=self.begin("beat-noindex");owner=scheduler.owner(self.trusted,self.workspace)
        index=scheduler.close_ended.__func__.__globals__["JOURNAL_INDEX"]
        path=scheduler.journal_path(owner,"beat-noindex-1",item["key"])
        scheduler.write_record(path,{"digest":"d","state":"pending","action":"heartbeat","request_id":"beat-noindex-1",
                                     "task_key":item["key"],"value":scheduler.store.get(item["key"])})
        with index.lock:index.folder=None;index.pending={}  # a restart with no trusted index
        with patch.object(scheduler,"_load_saved_index",return_value=False):
            self.assertEqual(scheduler.close_interrupted_heartbeats(),[])  # deferred
            self.assertTrue(scheduler.__dict__.get("reconcile_due"))
            scheduler._pending_scan(path.parent,None)  # the index fills: the listing now shows the heartbeat
            self.assertEqual([r["action"]for r in scheduler.reconcile_pending(dry_run=True)],["heartbeat"])
            scheduler.journal_rescan()
        self.assertEqual(json.loads(path.read_text())["state"],"abandoned")
        self.assertIsNone(scheduler.pending(item["key"]))
    def test_an_unproven_leftover_old_tree_refuses_the_rebase_and_is_kept(self):
        draft=self.moved("leftover-unproven");tree=Path(self.stored(draft)["workspace_path"]).parent
        previous=tree.parent/(tree.name+".premerge");previous.mkdir()
        with self.assertRaisesRegex(ValueError,"cannot confirm finished"):self.rebase(draft,"leftover-unproven-1")
        self.assertTrue(previous.exists())
    def test_an_unsaved_finish_keeps_the_marker_and_the_record_pending(self):
        draft=self.moved("finish-unsaved");item=self.stored(draft);real=type(self.broker)._save_work
        def save(broker,*a,**k):
            if "rebased"in item and "rebase_pending"not in item:raise OSError("disk full")
            return real(broker,*a,**k)
        with patch.object(type(self.broker),"_save_work",save):
            with self.assertRaises(OSError):self.rebase(draft,"finish-unsaved-1")
        self.assertIn("rebase_pending",item)
        self.assertEqual(self.record(draft,"finish-unsaved-1")["state"],"pending")
    def test_a_missing_tree_mid_swap_refuses_plainly_and_stays_fenced(self):
        draft=self.moved("tree-missing");item=self.stored(draft);tree=Path(item["workspace_path"]).parent
        item["rebase_pending"]={"onto":"x","request_id":"tree-missing-1"}
        tree.rename(tree.parent/(tree.name+".premerge"))  # stopped between the two renames
        with self.assertRaisesRegex(ValueError,"is missing"):self.rebase(draft,"tree-missing-1")
        self.assertIn("rebase_pending",item)
        self.assertEqual(self.record(draft,"tree-missing-1")["state"],"pending")
    def plant(self,label,rid):
        """A pending store-action record, as a broker stop leaves it."""
        scheduler=self.broker.scheduler;item=self.begin(label);owner=scheduler.owner(self.trusted,self.workspace)
        value=scheduler.store.get(item["key"])
        scheduler.journal_path(owner,rid,item["key"]);scheduler.journal_rescan()  # the startup fill; the index then tracks writes
        args={"action":"reserve","task_id":item["task_id"],"request_id":rid,"paths":["README.md"],
              "expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        digest=hashlib.sha256(fixtures.host.scheduler_module.ownership.canonical([owner,args]).encode()).hexdigest()
        scheduler.write_record(scheduler.journal_path(owner,rid,item["key"]),{"digest":digest,"state":"pending",
            "action":"reserve","request_id":rid,"task_key":item["key"],"value":value,"previous_job":None})
        return item,args
    def test_abandon_closes_pending_records_and_a_replay_is_refused_not_done(self):
        scheduler=self.broker.scheduler;item,args=self.plant("closed-abandon","closed-abandon-1")
        self.broker.mark_abandoned(self.stored(item))
        record=self.record(item,"closed-abandon-1")
        self.assertEqual((record["state"],record["error"]),("closed","closed: task ended, outcome unknown"))
        self.assertEqual((record["action"],record["task_key"]),("reserve",item["key"]))  # original fields kept
        self.assertIsNone(scheduler.pending(item["key"]));self.assertIsNone(scheduler.pending_refusal(item["key"]))
        with self.assertRaisesRegex(ValueError,"ended before its outcome was known; it was not run"):
            self.call("build_work",args)
        self.assertEqual(self.record(item,"closed-abandon-1")["state"],"closed")
    def test_startup_closes_records_of_ended_tasks_and_dry_run_lists_them(self):
        scheduler=self.broker.scheduler;item,_=self.plant("closed-start","closed-start-1")
        self.stored(item)["status"]="abandoned"  # ended while the broker was down: no end-of-task hook ran
        dry=scheduler.reconcile_pending(dry_run=True)
        self.assertIn(("closed-start-1","closed: task ended, outcome unknown"),[(r["request_id"],r["decision"])for r in dry])
        self.assertEqual(self.record(item,"closed-start-1")["state"],"pending")
        backlog=self.call("build_work",{"action":"pending_requests","backlog":True})["pending"]  # served before the lock
        self.assertIn("closed-start-1",[r["request_id"]for r in backlog])
        scheduler.reconcile_pending()
        self.assertEqual(self.record(item,"closed-start-1")["state"],"closed")
        self.assertIsNone(scheduler.pending(item["key"]))
    def test_an_open_task_keeps_its_pending_record(self):
        scheduler=self.broker.scheduler;item,_=self.plant("closed-open","closed-open-1")
        self.assertEqual(scheduler.close_ended(item["key"]),[])
        self.assertEqual(self.record(item,"closed-open-1")["state"],"pending")
    def test_startup_and_close_read_only_the_records_the_index_names(self):
        """#409: startup reconcile and close_ended never parse the whole journal (~207,000 records, 47 s)."""
        scheduler=self.broker.scheduler;folder=self.broker.work_dir/"scheduler-requests";folder.mkdir(mode=0o700,exist_ok=True)
        index=scheduler.close_ended.__func__.__globals__["JOURNAL_INDEX"];old=time.time()-3600
        for i in range(200):
            path=folder/("done%04d.json"%i);path.write_text(json.dumps({"request_id":"done%05d"%i,"task_key":"k","action":"reserve","state":"done"}))
            os.utime(path,(old,old))
        pending=folder/"pending0.json"
        pending.write_text(json.dumps({"request_id":"pend00001","task_key":"ended","action":"reserve","state":"pending","value":{"owner":"o"}}))
        os.utime(pending,(old,old));scheduler._pending_scan(folder,None)  # fills and saves the index
        with index.lock:index.folder=None;index.pending={}  # a restart: only the saved index remains
        reads=[];real=Path.read_text
        def read_text(path,*a,**k):
            if path.parent==folder:reads.append(path.name)
            return real(path,*a,**k)
        with patch.object(Path,"read_text",read_text):
            scheduler.close_interrupted_heartbeats();scheduler.reconcile_pending()
            with patch.object(scheduler,"task_ended",return_value=True):self.assertEqual(scheduler.close_ended("ended"),["pend00001"])
        self.assertTrue(set(reads)<={"pending0.json"},reads);self.assertLessEqual(len(reads),4)

class RegistryListTests(unittest.TestCase):
    """#409: open tasks are found past 1,000 finished rows."""
    _base=DraftRemergeTests._base;_d=DraftRemergeTests
    setUp=_d.setUp;tearDown=_d.tearDown;call=_d.call;begin=_d.begin
    def test_open_tasks_survive_more_than_a_thousand_finished_rows(self):
        store=self.broker.scheduler.store;item=self.begin("newest-open")
        with store.connect()as db:
            row=dict(db.execute("SELECT * FROM tasks WHERE id=?",(item["key"],)).fetchone())
            columns=",".join(row);marks=",".join("?"*len(row))
            for n in range(1100):
                db.execute("INSERT INTO tasks("+columns+")VALUES("+marks+")",
                           tuple({**row,"id":"finished-%05d"%n,"label":"finished-%05d"%n,"state":"complete","created":0}.values()))
            db.commit()
        self.assertNotIn(item["key"],[r["id"]for r in store.list()])  # the full listing stays bounded
        self.assertIn(item["key"],[r["id"]for r in store.list(open_only=True)])
        listed=self.call("build_work",{"action":"reservations","task_id":item["task_id"]})
        self.assertIn(item["task_id"],json.dumps(listed))

class RemergeAffectedTests(unittest.TestCase):
    """Which crates a re-merge can affect, from the Cargo dependency graph."""
    def test_independent_crates_keep_checks_and_dependent_ones_are_named(self):
        ownership=fixtures.host.scheduler_module.ownership
        with tempfile.TemporaryDirectory()as temp:
            root=Path(temp)/"v3"
            files={"Cargo.toml":'[workspace]\nmembers = ["crates/*"]\n',
                   "crates/a/Cargo.toml":'[package]\nname = "a"\n[dependencies]\nb = { path = "../b" }\n',
                   "crates/b/Cargo.toml":'[package]\nname = "b"\n',"crates/c/Cargo.toml":'[package]\nname = "c"\n'}
            for name,text in files.items():
                (root/name).parent.mkdir(parents=True,exist_ok=True);(root/name).write_text(text)
            affected=lambda landed,mine:ownership.remerge_affected(ownership.Components(root),landed,mine)
            self.assertEqual(affected(["v3/crates/c/src/lib.rs","v3/docs/x.md"],["v3/crates/a/src/lib.rs","v3/docs/x.md"]),[])
            self.assertEqual(affected(["v3/crates/b/src/lib.rs"],["v3/crates/a/src/lib.rs"]),["crates/a","crates/b"])
            self.assertEqual(affected(["v3/crates/a/src/lib.rs"],["v3/crates/b/src/lib.rs"]),["crates/a","crates/b"])
            self.assertEqual(affected(["v3/build.rs"],["v3/crates/c/src/lib.rs"]),[".","crates/c"])
            # Only shared build files still reach every check.
            for shared in ("v3/Cargo.toml","v3/Cargo.lock","v3/Dockerfile"):
                self.assertEqual(affected([shared],["v3/crates/c/src/lib.rs"]),[".","crates/c"])
            # web/ and ui/ changes keep Rust checks and name only the UI checks.
            self.assertEqual(affected(["v3/web/chat/chat.js"],["v3/crates/a/src/lib.rs"]),["ui"])
            self.assertEqual(affected(["v3/ui/chat/chat.json"],["v3/src/main.rs"]),["ui"])
            # config/ and abilities/ are no compile inputs: every check is kept.
            self.assertEqual(affected(["v3/config/system/x.json"],["v3/crates/a/src/lib.rs"]),[])
            self.assertEqual(affected(["v3/abilities/x/tool.json"],["v3/crates/a/src/lib.rs","v3/web/x.js"]),[])
            # A crate change keeps UI checks: no "ui" in the result.
            self.assertEqual(affected(["v3/crates/b/src/lib.rs"],["v3/web/x.js","v3/crates/a/src/lib.rs"]),["crates/a","crates/b"])

    def test_carried_checks_count_only_for_the_kinds_kept(self):
        digests=fixtures.host.checked_digests
        item={"checks_carried":{"inputs_sha256":"new","from_inputs_sha256":"old","kinds":["check","test","crate","fmt","clippy"]}}
        self.assertIn("old",digests(item,"new","test"))
        self.assertNotIn("old",digests(item,"new","ui_test"))
        self.assertIn("old",digests({"checks_carried":{"inputs_sha256":"new","from_inputs_sha256":"old"}},"new","ui_test"))

class QueueOrderTests(unittest.TestCase):
    """Refinement 7: exclusive scopes are granted in queue order, so a later job never takes one an earlier waiting job needs."""
    def test_later_job_cannot_take_a_scope_an_earlier_refused_job_wants(self):
        scopes={"old":{"execution:rust-build","module:workspace"},"new":{"execution:rust-build"},"other":{"execution:rust-check"},"busy":{"module:workspace"}}
        stub=types.SimpleNamespace(job_scopes=lambda job:scopes[job["job_id"]],
            execution_eligible=lambda job,active:not any(scopes[job["job_id"]]&scopes[a["job_id"]]for a in active))
        eligible=lambda job,active,reserved:fixtures.host.scheduler_module.Scheduler.queue_eligible(stub,job,active,reserved)
        reserved=set();active=[{"job_id":"busy"}]
        self.assertFalse(eligible({"job_id":"old"},active,reserved))
        self.assertFalse(eligible({"job_id":"new"},active,reserved))
        self.assertTrue(eligible({"job_id":"other"},active,reserved))
        self.assertTrue(eligible({"job_id":"new"},active,set()))

    def test_installed_broker_release_reserves_no_scope_so_app_work_never_holds_it(self):
        # A host_service_deploy publishes broker bytes broker_install already installed: no compile, no build slot.
        store=types.SimpleNamespace(get=lambda _id:{"scopes":["module:broker","module:general","path:build-service/host.py"]})
        stub=types.SimpleNamespace(store=store)
        scopes=lambda job:fixtures.host.scheduler_module.Scheduler.job_scopes(stub,job)
        broker={"job_id":"broker","operation":"host_service_deploy","ownership_id":"t"}
        app={"job_id":"app","operation":"build_deploy","ownership_id":"t"}
        self.assertEqual(scopes(broker),set())
        self.assertIn("execution:rust-build",scopes(app))
        # An earlier queued app release that reserved module:broker no longer holds the broker release back.
        stub.job_scopes=scopes;stub.execution_eligible=lambda job,active:not any(scopes(job)&scopes(a)for a in active)
        reserved={"module:broker","execution:rust-build"}
        self.assertTrue(fixtures.host.scheduler_module.Scheduler.queue_eligible(stub,broker,[app],reserved))

class LiveFileTests(unittest.TestCase):
    def setUp(self):
        self.release=fixtures.host.release;self.validate=fixtures.host.context_digest
    def manifest(self,*files):
        return json.dumps({"version":1,"files":list(files)})
    def blob(self,files):
        return fixtures.context(extra=files)
    def test_manifest_accepts_config_files_and_rejects_code_or_broker_paths(self):
        release=self.release
        parse=lambda *files:release.live_patterns({release.LIVE_MANIFEST:(0o644,self.manifest(*files).encode())})
        self.assertEqual(parse("ui/chat/chat.json","crates/modules/models/providers/*.json"),
                         ("v3/crates/modules/models/providers/*.json","v3/ui/chat/chat.json"))
        self.assertEqual(release.live_patterns({}),())
        for bad in ("src/main.rs","build-service/scheduler-defaults.json","tests/a.json","data/config/chat.json",
                    "crates/a*/x.json","*/x.json","ui/icon.svg","ui/../src/a.json","live-files.json",".git/config.json","ui/a b.json"):
            with self.assertRaises(ValueError,msg=bad):parse(bad)
        with self.assertRaises(ValueError):parse(*[f"ui/{n}.json"for n in range(257)])
        patterns=parse("crates/modules/models/providers/*.json")
        self.assertTrue(release.is_live("v3/crates/modules/models/providers/deepseek.json",patterns))
        self.assertFalse(release.is_live("v3/crates/modules/models/providers/old/deepseek.json",patterns))
        self.assertFalse(release.is_live("v3/crates/modules/models/src/lib.rs",patterns))
        # A whole folder segment may be `*`: one folder, any name, never deeper or shallower.
        self.assertTrue(release.is_live("v3/abilities/Core/base/base.svg",parse("abilities/*/*/*.svg")))
        tools=parse("abilities/*/*/tools/*/*.json")
        self.assertTrue(release.is_live("v3/abilities/Core/base/tools/calculate/calculate.tool.json",tools))
        self.assertFalse(release.is_live("v3/abilities/Core/base/tools/calculate.tool.json",tools))
        self.assertFalse(release.is_live("v3/abilities/Core/base/x/tools/calculate/calculate.tool.json",tools))
        self.assertFalse(release.is_live("v3/abilities/Core/base/skills/calculate/calculate.tool.json",tools))
    def test_tasks_change_live_files_against_their_base_and_can_list_new_ones(self):
        release=self.release
        manifest=self.manifest("ui/chat.json")
        # The release keeps stale bytes; the task began after an in-place edit.
        live=self.blob({release.LIVE_MANIFEST:manifest,"v3/ui/chat.json":"{}","v3/README.md":"a"})
        base=self.blob({release.LIVE_MANIFEST:manifest,"v3/ui/chat.json":'{"x":1}',"v3/README.md":"a"})
        edited=self.blob({release.LIVE_MANIFEST:manifest,"v3/ui/chat.json":'{"x":2}',"v3/README.md":"b"})
        merged,changed=release.candidate(base,edited,live,self.validate)
        self.assertEqual(changed,["v3/README.md","v3/ui/chat.json"])
        self.assertEqual(release.entries(merged,self.validate)["v3/ui/chat.json"][1],b'{"x":2}')
        _,changed=release.candidate(base,edited,live,self.validate,skip_live=True)
        self.assertEqual(changed,["v3/README.md"])
        # The checkout still holds the task's base bytes: no drift, and promotion writes the task's bytes.
        report=release.checkout_drift(live,base,merged,["v3/ui/chat.json"],self.validate,base_blob=base)
        self.assertEqual((report["status"],report["total"]),("synchronized",0))
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);(root/"ui").mkdir();(root/"ui/chat.json").write_text('{"x":1}')
            release.promote_checkout(root,live,merged,["v3/ui/chat.json"],self.validate,standalone=True,base_blob=base)
            self.assertEqual((root/"ui/chat.json").read_text(),'{"x":2}')
            # An in-place edit made after the task began is a conflict, never overwritten.
            (root/"ui/chat.json").write_text('{"x":3}')
            moved=self.blob({release.LIVE_MANIFEST:manifest,"v3/ui/chat.json":'{"x":3}',"v3/README.md":"a"})
            report=release.checkout_drift(live,moved,merged,["v3/ui/chat.json"],self.validate,base_blob=base)
            self.assertEqual([(row["path"],row["promotion_conflict"])for row in report["files"]],[("ui/chat.json",True)])
            with self.assertRaisesRegex(ValueError,"checkout changed during release"):
                release.promote_checkout(root,live,merged,["v3/ui/chat.json"],self.validate,standalone=True,base_blob=base)
            self.assertEqual((root/"ui/chat.json").read_text(),'{"x":3}')
        # Creating a file and listing it in the same task is an ordinary source change.
        listed=self.blob({release.LIVE_MANIFEST:self.manifest("ui/chat.json","ui/new.json"),"v3/ui/chat.json":"{}","v3/ui/new.json":"{}","v3/README.md":"a"})
        _,changed=release.candidate(live,listed,live,self.validate)
        self.assertEqual(changed,[release.LIVE_MANIFEST,"v3/ui/new.json"])
        broken=self.blob({release.LIVE_MANIFEST:self.manifest("src/main.rs"),"v3/ui/chat.json":"{}","v3/README.md":"a"})
        with self.assertRaisesRegex(ValueError,"live-files.json"):release.candidate(live,broken,live,self.validate)
    def held(self,base_text,task_text,checkout_text,release_text=None):
        """A live doc: release snapshot, task base and draft, and the checkout's current bytes."""
        manifest=self.manifest("docs/r.md")
        blob=lambda text:self.blob({self.release.LIVE_MANIFEST:manifest,"v3/docs/r.md":text,"v3/README.md":"a"})
        return blob(base_text),blob(task_text),blob(base_text if release_text is None else release_text),blob(checkout_text)
    def test_held_file_changed_on_different_lines_keeps_both(self):
        base,task,live,checkout=self.held("a\nb\nc\nd\ne\n","A\nb\nc\nd\ne\n","a\nb\nc\nd\nE\n","a\nb\nc\nd\nE\n")
        merged,_=self.release.candidate(base,task,live,self.validate,checkout=checkout)
        self.assertEqual(self.release.entries(merged,self.validate)["v3/docs/r.md"][1],b"A\nb\nc\nd\nE\n")
    def test_held_file_changed_on_the_same_line_is_a_conflict(self):
        base,task,live,checkout=self.held("a\nb\nold\nd\n","a\nb\nTASK\nd\n","a\nb\nLIVE\nd\n","a\nb\nLIVE\nd\n")
        with self.assertRaises(self.release.SourceConflict)as caught:
            self.release.candidate(base,task,live,self.validate,checkout=checkout)
        self.assertEqual([(r["path"],r["base_lines"])for r in caught.exception.conflicts],[("docs/r.md",["3-3"])])
    def test_held_file_saved_in_place_before_the_task_began_takes_the_task_bytes(self):
        # The release snapshot is stale; the checkout equals the task's base, so nothing else changed it.
        base,task,live,checkout=self.held('{"x":1}','{"x":2}','{"x":1}',release_text="{}")
        merged,_=self.release.candidate(base,task,live,self.validate,checkout=checkout)
        self.assertEqual(self.release.entries(merged,self.validate)["v3/docs/r.md"][1],b'{"x":2}')
    def test_untouched_live_files_come_from_the_checkout_not_the_release_snapshot(self):
        # Live-config commits after the last release deleted one live doc and changed another; a draft rebase must keep them.
        release,manifest=self.release,self.manifest("docs/*.md")
        live=self.blob({release.LIVE_MANIFEST:manifest,"v3/docs/old.md":"gone","v3/docs/p.md":"true","v3/README.md":"a","v3/src/a.rs":"1"})
        checkout=self.blob({release.LIVE_MANIFEST:manifest,"v3/docs/p.md":"false","v3/README.md":"a","v3/src/a.rs":"1"})
        base=release.rebased_base(live,checkout,self.validate)
        task=self.blob({release.LIVE_MANIFEST:manifest,"v3/docs/p.md":"false","v3/README.md":"a","v3/src/a.rs":"2"})
        merged,_=release.candidate(base,task,live,self.validate,allow_empty=True,checkout=checkout)
        files=release.entries(merged,self.validate)
        self.assertNotIn("v3/docs/old.md",files)
        self.assertEqual(files["v3/docs/p.md"][1],b"false")
        self.assertEqual(files["v3/src/a.rs"][1],b"2")
        self.assertEqual(release.changed_paths(base,merged,self.validate),["src/a.rs"])
    def test_live_edits_are_not_checkout_drift(self):
        release=self.release
        live=self.blob({release.LIVE_MANIFEST:self.manifest("ui/chat.json"),"v3/ui/chat.json":"{}","v3/README.md":"a"})
        checkout=self.blob({release.LIVE_MANIFEST:self.manifest("ui/chat.json"),"v3/ui/chat.json":'{"x":1}',"v3/README.md":"a"})
        report=release.checkout_drift(live,checkout,live,[],self.validate)
        self.assertEqual((report["status"],report["total"]),("synchronized",0))
        other=self.blob({release.LIVE_MANIFEST:self.manifest("ui/chat.json"),"v3/ui/chat.json":'{"x":1}',"v3/README.md":"b"})
        report=release.checkout_drift(live,other,live,[],self.validate)
        self.assertEqual([row["path"]for row in report["files"]],["README.md"])
        self.assertEqual(report["digest"],release.checkout_drift(live,self.blob({release.LIVE_MANIFEST:self.manifest("ui/chat.json"),
            "v3/ui/chat.json":'{"x":2}',"v3/README.md":"b"}),live,[],self.validate)["digest"])
    def test_committer_commits_only_settled_live_paths_and_keeps_staged_work(self):
        import subprocess,threading
        with tempfile.TemporaryDirectory()as folder:
            root=Path(folder)
            git=lambda *args:subprocess.run(["git","-C",folder,"-c","user.name=t","-c","user.email=t@example.test",*args],check=True,capture_output=True,text=True).stdout
            git("init","-q");(root/"ui").mkdir();(root/"ui/chat.json").write_text("{}");(root/"README.md").write_text("a")
            git("add","-A");git("commit","-q","-m","base")
            def command(argv,timeout=None,private_raw=False,**_):
                return subprocess.run([argv[0],"-c","user.name=t","-c","user.email=t@example.test",*argv[1:]],check=True,capture_output=True,text=True).stdout
            runner=types.SimpleNamespace(command=command,git_lock=threading.Lock())
            patterns=("v3/ui/*.json",)
            (root/"README.md").write_text("staged");git("add","README.md")
            (root/"ui/chat.json").write_text('{"x":1}');(root/"ui/new.json").write_text("{}")
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":folder}):
                commit_live=fixtures.host.Runner.commit_live
                self.assertIsNone(commit_live(runner,patterns,now=time.time()))
                head=commit_live(runner,patterns,now=time.time()+60)
                self.assertIsNone(commit_live(runner,patterns,now=time.time()+60))
            self.assertEqual(git("rev-parse","HEAD").strip(),head)
            self.assertEqual(git("show","--name-only","--format=%s","HEAD").split(),["Live","config","edit:","ui/chat.json,","ui/new.json","ui/chat.json","ui/new.json"])
            self.assertEqual(git("diff","--cached","--name-only").split(),["README.md"])
            self.assertEqual(git("show","HEAD:ui/chat.json"),'{"x":1}')
            # A file still equal to its published release was promoted; the release commit owns it.
            (root/"ui/released.json").write_text("{}");(root/"ui/edited.json").write_text("{}")
            released=lambda path:{"ui/released.json":b"{}","ui/edited.json":b"[]"}.get(path)
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":folder}):
                fixtures.host.Runner.commit_live(runner,patterns,now=time.time()+60,released=released)
            self.assertEqual(git("show","--name-only","--format=","HEAD").split(),["ui/edited.json"])
            self.assertIn("ui/released.json",git("status","--porcelain"))
    def test_committer_commits_a_restore_to_the_released_bytes(self):
        # A capacity test raises a live value (auto-committed), then restores the released
        # bytes: the restore differs from HEAD and must be committed too.
        import subprocess,threading
        with tempfile.TemporaryDirectory()as folder:
            root=Path(folder)
            git=lambda *args:subprocess.run(["git","-C",folder,"-c","user.name=t","-c","user.email=t@example.test",*args],check=True,capture_output=True,text=True).stdout
            git("init","-q");(root/"config").mkdir();(root/"config/loop.json").write_text('{"max":10}')
            git("add","-A");git("commit","-q","-m","release")
            def command(argv,timeout=None,private_raw=False,**_):
                return subprocess.run([argv[0],"-c","user.name=t","-c","user.email=t@example.test",*argv[1:]],check=True,capture_output=True,text=True).stdout
            runner=types.SimpleNamespace(command=command,git_lock=threading.Lock())
            patterns=("v3/config/*.json",)
            released=lambda path:{"config/loop.json":b'{"max":10}'}.get(path)
            commit_live=lambda:fixtures.host.Runner.commit_live(runner,patterns,now=time.time()+60,released=released)
            with patch.dict(fixtures.host.CONFIG,{"checkout_root":folder}):
                (root/"config/loop.json").write_text('{"max":64}')
                self.assertIsNotNone(commit_live())
                self.assertEqual(git("show","HEAD:config/loop.json"),'{"max":64}')
                (root/"config/loop.json").write_text('{"max":10}')
                self.assertIsNotNone(commit_live())
                self.assertIsNone(commit_live())
            self.assertEqual(git("show","HEAD:config/loop.json"),'{"max":10}')
            self.assertEqual(git("status","--porcelain"),"")
class LiveFileAccessTests(unittest.TestCase):
    def setUp(self):
        self.release=fixtures.host.release
    def test_loop_mounts_whole_checkout_read_only_and_stays_a_loop(self):
        with tempfile.TemporaryDirectory()as folder:
            root=Path(folder)/"release";(root/"v3/abilities").mkdir(parents=True)
            loop={"Mounts":[{"Type":"bind","Source":"/checkout/plugins","Target":"/code/plugins","ReadOnly":True},
                            {"Type":"bind","Source":"/old","Target":"/opt/v3/plugins/abilities","ReadOnly":True}]}
            mounted=self.release.release_mounts(loop,root)["Mounts"]
            checkout=next(m for m in mounted if m["Target"]=="/code")
            self.assertEqual((checkout["Source"],checkout["ReadOnly"]),("/checkout",True))
            # A read-only checkout does not make the loop look like the API on the next release.
            self.assertEqual(self.release.release_mounts({"Mounts":mounted},root)["Mounts"],mounted)
            # A loop holding both mounts (as deployed) must never produce a duplicate target.
            both=[*mounted,{"Type":"bind","Source":"/checkout/plugins","Target":"/code/plugins","ReadOnly":True}]
            targets=[m["Target"]for m in self.release.release_mounts({"Mounts":both},root)["Mounts"]]
            self.assertEqual(len(targets),len(set(targets)));self.assertIn("/code",targets)
    def test_expose_and_write_live_files(self):
        with tempfile.TemporaryDirectory()as folder:
            root=Path(folder);folder_path=root/"crates/x";folder_path.mkdir(parents=True);folder_path.chmod(0o700)
            live=folder_path/"a.json";live.write_text("{}");live.chmod(0o600);(folder_path/"b.rs").write_text("")
            (folder_path/"b.rs").chmod(0o600)
            self.release.expose_live(root,("v3/crates/x/*.json",))
            self.assertEqual(live.stat().st_mode&0o777,0o644);self.assertEqual(folder_path.stat().st_mode&0o777,0o705)
            self.assertEqual((folder_path/"b.rs").stat().st_mode&0o777,0o600)
            import hashlib
            current=hashlib.sha256(b"{}").hexdigest()
            with self.assertRaisesRegex(ValueError,"changed"):self.release.write_live(root,"crates/x/a.json",b'{"a":1}',None)
            digest=self.release.write_live(root,"crates/x/a.json",b'{"a":1}',current)
            self.assertEqual((live.read_text(),digest),('{"a":1}',hashlib.sha256(b'{"a":1}').hexdigest()))
            with self.assertRaisesRegex(ValueError,"changed"):self.release.write_live(root,"crates/x/a.json",b"{}",current)
            self.release.write_live(root,"crates/x/new.json",b"{}",None)
            (root/"link").symlink_to(folder_path)
            with self.assertRaisesRegex(ValueError,"link"):self.release.write_live(root,"link/a.json",b"{}",digest)
            self.assertEqual(sorted(p.name for p in folder_path.iterdir()),["a.json","b.rs","new.json"])
            with self.assertRaisesRegex(ValueError,"changed"):self.release.write_live(root,"crates/x/new.json",None,digest)
            self.assertIsNone(self.release.write_live(root,"crates/x/new.json",None,current))
            self.assertFalse((folder_path/"new.json").exists())
            # `*` folder segments expose every matching folder's files.
            deep=root/"abilities/Core/base/tools/calc";deep.mkdir(parents=True);(deep/"calc.tool.json").write_text("{}")
            (deep/"calc.tool.json").chmod(0o600);deep.chmod(0o700)
            self.release.expose_live(root,("v3/abilities/*/*/tools/*/*.json",))
            self.assertEqual(((deep/"calc.tool.json").stat().st_mode&0o777,deep.stat().st_mode&0o777),(0o644,0o705))
    def test_broker_writes_only_listed_valid_files(self):
        broker=types.SimpleNamespace(live_patterns=lambda:("v3/ui/chat.json",),runner=types.SimpleNamespace(git_lock=__import__("threading").Lock()))
        write=lambda args:fixtures.host.Broker.live_file_write(broker,args)
        with tempfile.TemporaryDirectory()as folder,patch.dict(fixtures.host.CONFIG,{"checkout_root":folder}),\
                patch.object(fixtures.host,"AUTHORSHIP",Path(folder)/"authorship.jsonl"):
            (Path(folder)/"ui").mkdir();(Path(folder)/"ui/chat.json").write_text("{}")
            import hashlib
            with self.assertRaisesRegex(ValueError,"not a live file"):write({"path":"ui/app.js","content":"x","expected_sha256":None})
            with self.assertRaisesRegex(ValueError,"invalid"):write({"path":"ui/chat.json","content":"{","expected_sha256":hashlib.sha256(b"{}").hexdigest()})
            result=write({"path":"ui/chat.json","content":'{"a":1}',"expected_sha256":hashlib.sha256(b"{}").hexdigest()})
            self.assertEqual(result["sha256"],hashlib.sha256(b'{"a":1}').hexdigest())
            with self.assertRaisesRegex(ValueError,"or delete"):write({"path":"ui/chat.json","content":"{}","delete":True,"expected_sha256":result["sha256"]})
            with self.assertRaisesRegex(ValueError,"or delete"):write({"path":"ui/chat.json","delete":False,"expected_sha256":result["sha256"]})
            self.assertEqual(write({"path":"ui/chat.json","delete":True,"expected_sha256":result["sha256"]}),{"sha256":None})
            self.assertFalse((Path(folder)/"ui/chat.json").exists())
class ConfigurationTests(unittest.TestCase):
 def account(self,name):return types.SimpleNamespace(pw_name=name,pw_uid=2301 if name=="builder" else 2402,pw_gid=2301,pw_dir="/srv/build-home")
 def test_arbitrary_account_paths_and_two_instances(self):
  for ident,root in (("one","/srv/one"),("two","/srv/two")):
   value=config.defaults(root);value.update(instance=ident,service_account="builder",source_owner="owner",api_container=ident+"-api",loop_container=ident+"-loop",runtime_root=root+"/sockets",service_dir="/var/lib/webagent/"+ident+"/build-service/releases/test")
   with patch.object(config.pwd,"getpwnam",side_effect=self.account):result=config.validate(value)
   self.assertEqual(result["service_uid"],2301);self.assertEqual(result["source_uid"],2402)
   self.assertEqual(result["checkout_root"],root);self.assertEqual(result["api_container"],ident+"-api")
 def test_rejects_paths_targets_and_colliding_identities(self):
  value=config.defaults("/srv/one");value.update(service_account="builder",source_owner="owner")
  for overrides in ({"checkout_root":"/srv/../private"},{"checkout_root":"/srv/x,secret"},{"api_container":"webagent"},{"loop_container":value["api_container"]},{"port":True},{"app_uid":2301},{"public_origin":"https://user:password@example.invalid"}):
   with patch.object(config.pwd,"getpwnam",side_effect=self.account),self.assertRaises(ValueError):config.validate({**value,**overrides})
 def test_api_thread_budget_is_bounded_and_legacy_compatible(self):
  """A protected operator budget is typed; omitted legacy values remain 256."""
  value=config.defaults("/srv/one");value.update(service_account="builder",source_owner="owner")
  with patch.object(config.pwd,"getpwnam",side_effect=self.account):
   for invalid in (True,0,255,4097):
    with self.assertRaises(ValueError):config.validate({**value,"api_pids_limit":invalid})
   legacy={k:v for k,v in value.items()if k!="api_pids_limit"}
   self.assertEqual(config.validate(legacy)["api_pids_limit"],256)
   self.assertEqual(config.validate({**value,"api_pids_limit":1024})["api_pids_limit"],1024)
 def test_build_tuning_defaults_and_bounds(self):
  value=config.defaults("/srv/one");value.update(service_account="builder",source_owner="owner")
  with patch.object(config.os,"cpu_count",return_value=12),patch.object(config.pwd,"getpwnam",side_effect=self.account):
   policy=config.validate(value)["scheduler"]
   self.assertEqual((policy["cargo_build_jobs"],policy["test_threads"],policy["release_cpu_shares"],policy["cpu_phase_weights"]),(10,8,2,{}))
   self.assertEqual(policy["cpu_floor_millis"]["default"],100)
   tuned=config.validate({**value,"scheduler":{**value["scheduler"],"cpu_phase_weights":{"test":2},"test_threads":6}})["scheduler"]
   self.assertEqual((tuned["cpu_phase_weights"],tuned["test_threads"]),({"test":2},6))
   self.assertEqual(policy["phase_pids_limit"],1024)
   for override in ({"cargo_build_jobs":65},{"test_threads":0},{"phase_pids_limit":255},{"phase_pids_limit":16385},{"phase_pids_limit":"2048"},{"release_cpu_shares":1},{"cpu_phase_weights":{"test":0}},
                    {"cpu_phase_weights":{"test":1.5}},{"cpu_floor_millis":{"test":1000}},{"cpu_floor_millis":{"default":50}},{"unknown_knob":1}):
    with self.assertRaises(ValueError):config.validate({**value,"scheduler":{**value["scheduler"],**override}})
 def test_cpu_policy_requires_typed_budget_and_host_headroom(self):
  value=config.defaults("/srv/one");value.update(service_account="builder",source_owner="owner")
  with patch.object(config.os,"cpu_count",return_value=4),patch.object(config.pwd,"getpwnam",side_effect=self.account):
   for budget in (True,-1,999,3001):
    with self.assertRaises(ValueError):config.validate({**value,"scheduler":{**value["scheduler"],"cpu_budget_millis":budget}})
   for priority in ("",None,"unlimited"):
    with self.assertRaises(ValueError):config.validate({**value,"scheduler":{**value["scheduler"],"cpu_priority":priority}})
   accepted=config.validate({**value,"scheduler":{**value["scheduler"],"cpu_priority":"broker","cpu_budget_millis":3000}})
   self.assertEqual(config.cpu_policy(accepted["scheduler"]),{"cpu_priority":"broker","cpu_budget_millis":3000})

 def test_unprotected_config_rejected(self):
  with tempfile.TemporaryDirectory() as base:
   path=Path(base)/"config";path.write_text("{}");path.chmod(0o666)
   with self.assertRaises(PermissionError):config.load(path)
   link=Path(base)/"link";link.symlink_to(path)
   with self.assertRaises(PermissionError):config.load(link)
class LiveResourcePolicyTests(unittest.TestCase):
 def test_reload_requires_operator_protected_revision_and_matching_helper(self):
  from unittest.mock import Mock
  host=fixtures.host;broker=object.__new__(host.Broker);broker.runner=Mock();broker.resources=Mock()
  policy=host._config_module.resource_policy(host.CONFIG["scheduler"])
  fresh={**host.CONFIG,"scheduler":{**host.CONFIG["scheduler"],**policy,"cpu_priority":"broker"}}
  args={"action":"reload_resource_policy","expected_policy_sha256":"old","policy_sha256":host._config_module.resource_policy_digest(fresh["scheduler"])}
  with self.assertRaises(PermissionError):broker.reload_resource_policy(args,{})
  broker.resources.adopt_resource_policy.assert_not_called()
  with patch.object(host._config_module,"load",return_value=fresh),patch.object(host,"CONFIG",{**host.CONFIG,"scheduler":dict(host.CONFIG["scheduler"])}):
   with self.assertRaises(ValueError):broker.reload_resource_policy({**args,"policy_sha256":"wrong"},{"local_caller":True})
   broker.runner.resource_request.return_value={"sha256":"wrong","values":{}}
   with self.assertRaises(ValueError):broker.reload_resource_policy(args,{"local_caller":True})
   broker.resources.adopt_resource_policy.assert_not_called()
   broker.runner.resource_request.return_value={"sha256":host._config_module.memory_policy_digest(fresh["scheduler"]),"values":host._config_module.memory_policy(fresh["scheduler"])}
   broker.reload_resource_policy(args,{"local_caller":True})
   broker.resources.adopt_resource_policy.assert_called_once_with(fresh["scheduler"],"old")
   changed={**fresh,"port":1}
   with patch.object(host._config_module,"load",return_value=changed),self.assertRaisesRegex(ValueError,"maintenance"):broker.reload_resource_policy(args,{"local_caller":True})

class MaintenanceTests(unittest.TestCase):
 def setUp(self):
  self.temp=tempfile.TemporaryDirectory();self.state=Path(self.temp.name)/"jobs";self.runner=fixtures.FakeRunner()
  self.broker=fixtures.host.Broker(self.state,self.runner);self.sid=str(uuid.uuid4())
  self.trusted={"user_id":"codex-local","session_id":self.sid,"lease_until":time.time()+30,"access_fingerprint":"f"*64,"local_caller":True}
 def tearDown(self):self.broker.shutdown();self.temp.cleanup()
 def call(self,name,args,trusted=None):return self.broker.handle({"id":"fixture","name":name,"arguments":args,"workspace":self.sid,"trusted":trusted or self.trusted})
 def test_drain_persists_admits_task_work_and_blocks_other_new_work(self):
  self.call("build_service_maintenance",{"action":"drain","task_id":"migration-task"})
  result=self.call("v3_build_work",{"action":"begin","task_id":"another-task","summary":"Queued behind drain","mode":"isolated"});self.assertEqual(result["status"],"open")
  with self.assertRaisesRegex(PermissionError,"drained"):self.call("v3_build_rebuild_checkout",{})
  result=self.call("v3_build_work",{"action":"begin","task_id":"migration-task","summary":"Allowed","mode":"isolated"});self.assertEqual(result["status"],"open")
  self.broker.shutdown();self.broker=fixtures.host.Broker(self.state,self.runner)
  self.assertTrue(self.call("build_service_maintenance",{"action":"status"})["drained"])
  self.call("build_service_maintenance",{"action":"resume"})
  result=self.call("v3_build_work",{"action":"begin","task_id":"third-task","summary":"Allowed","mode":"isolated"});self.assertEqual(result["status"],"open")
 def test_a_pause_outlives_an_installs_drain_and_a_restart(self):
  act=lambda action,**args:self.call("build_service_maintenance",{"action":action,**args})
  act("pause",minutes=30,allow_tasks=["mine"]);until=act("status")["pause"]["until"]
  act("hold",task_id="install");act("drain",task_id="install");self.assertTrue(act("status")["drained"])
  self.broker.shutdown();self.broker=fixtures.host.Broker(self.state,self.runner)
  state=act("resume",task_id="install");self.assertEqual((state["drained"],state["pause"]["until"]),(False,until))
  self.assertIn("paused until",self.broker._queue_pause("other"));self.assertIsNone(self.broker._queue_pause("mine"))
  act("drain",task_id="install");state=act("unpause")
  self.assertNotIn("pause",state);self.assertTrue(state["drained"])  # ending a pause never ends an install's drain
  with self.assertRaises(PermissionError):act("drain",minutes=5)
 def test_app_cannot_open_maintenance_or_override_with_task_id(self):
  app={k:v for k,v in self.trusted.items() if k!="local_caller"}
  with self.assertRaises(PermissionError):self.call("build_service_maintenance",{"action":"drain"},app)
  self.call("build_service_maintenance",{"action":"drain","task_id":"migration-task"})
  with self.assertRaises(PermissionError):self.call("v3_build_rebuild_checkout",{"task_id":"migration-task"},app)

class MountBoundaryTests(unittest.TestCase):
 def test_pinned_inode_survives_path_replacement_and_rejects_symlink(self):
  import os
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);source=root/"session";source.mkdir();identity=source.stat().st_ino
   with fixtures.host.pinned_directory(root,"session",os.getuid()) as mount:
    source.rename(root/"original");source.symlink_to("/etc",target_is_directory=True)
    self.assertEqual(Path(mount).stat().st_ino,identity)
   with self.assertRaises(OSError):
    with fixtures.host.pinned_directory(root,"session"):pass

class ExecutorControlMountTests(unittest.TestCase):
 def test_executor_control_folder_is_on_a_writable_mount(self):
  # The executor container is --read-only; the control folder its entrypoint creates must
  # sit under one of workspace_task's tmpfs mounts (da6a488 moved it off and broke startup).
  import re
  service=Path(__file__).resolve().parents[1]/"build-service"
  control=re.search(r'control=Path\("([^"]+)"\)',(service/"workspace_executor.py").read_text()).group(1)
  host=(service/"host.py").read_text()
  task=host[host.index("def workspace_task"):]
  argv=task[:task.index("workspace_executor.py")]
  mounts=re.findall(r'"--tmpfs","([^:"]+):rw',argv)
  self.assertIn("--read-only",argv)
  self.assertTrue(any(control==m or control.startswith(m.rstrip("/")+"/") for m in mounts),(control,mounts))
class InitialPublicationTests(unittest.TestCase):
 def test_first_workspace_request_stages_snapshot_before_release_id(self):
  from unittest.mock import Mock
  import os
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);workspace=str(uuid.uuid4());(root/workspace).mkdir()
   runner=Mock();runner.snapshot.return_value=b"immutable-source"
   runner.stage_assets.side_effect=RuntimeError("publication checkpoint")
   broker=fixtures.host.Broker(root/"jobs",runner)
   trusted={"user_id":"operator","session_id":workspace,"lease_until":time.time()+30,"access_fingerprint":"f"*64,"local_caller":True}
   try:
    with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"workspace_root":str(root),"worker_uid":os.getuid(),"instance":"fresh"}),patch.object(fixtures.host,"ASSET_ROOT",root/"assets"),patch.object(fixtures.host,"context_digest",return_value=("f"*64,{})):
     with self.assertRaisesRegex(RuntimeError,"publication checkpoint"):broker.workspace_request("source_review",{},trusted,workspace)
    args=runner.stage_assets.call_args.args
    self.assertEqual(args[0],b"immutable-source")
    self.assertEqual(str(uuid.UUID(args[1])),args[1])
   finally:broker.shutdown()

class WorkspaceVolumeTests(unittest.TestCase):
 def test_pinned_volumes_are_removed_after_executor_failure(self):
  from unittest.mock import Mock
  import os
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);base=root/"workspace";selected=root/"release"
   base.mkdir();selected.mkdir();runner=fixtures.host.Runner();runner.command=Mock(return_value="created")
   with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"worker_uid":os.getuid(),"service_uid":os.getuid()}),patch.object(fixtures.host.subprocess,"run") as cleanup:
    with self.assertRaisesRegex(RuntimeError,"executor"):
     with runner.workspace_volumes(base,selected) as volumes:
      self.assertEqual(len(volumes),2)
      for command in runner.command.call_args_list:
       self.assertTrue(any(arg.startswith("device=/proc/") for arg in command.args[0]))
      raise RuntimeError("executor")
    self.assertEqual(cleanup.call_count,2)
    self.assertEqual({call.args[0][-1] for call in cleanup.call_args_list},set(volumes))

class PublishedPermissionsTests(unittest.TestCase):
 def test_source_and_index_are_traversable_for_distinct_container_uid(self):
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);source=root/"v3";index=root/".code-index"
   source.mkdir(mode=0o700);index.mkdir(mode=0o700)
   (source/"Cargo.toml").write_text("source");(index/"manifest.json").write_text("index")
   fixtures.host.Runner().readable_assets(root)
   for path in (root,source,index):self.assertEqual(path.stat().st_mode&0o777,0o755)
   (root/"escape").symlink_to("/etc")
   with self.assertRaises(PermissionError):fixtures.host.Runner().readable_assets(root)

class ExecutorResponseTests(unittest.TestCase):
 def test_json_booleans_are_parsed_before_log_redaction(self):
  from unittest.mock import Mock
  import contextlib
  runner=fixtures.host.Runner();runner.command=Mock(return_value='{"status":"success","truncated":false}')
  @contextlib.contextmanager
  def volumes(*args):yield ("workspace-volume","source-volume")
  runner.workspace_volumes=volumes
  with patch.object(fixtures.host.subprocess,"run"):
   result=runner.workspace_task(Path("/workspace/session"),Path("/source/release"),"image","source_review",{}, {"lease_until":time.time()+30})
  self.assertFalse(result["truncated"])
  self.assertTrue(runner.command.call_args.kwargs["private_raw"])

class OriginConfigurationTests(unittest.TestCase):
 def test_ui_verification_uses_configured_instance_origin(self):
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);entry=root/"current/v3/web/index.html";entry.parent.mkdir(parents=True);entry.write_bytes(b"app")
   connection=Mock();response=connection.getresponse.return_value;response.status=200;response.read.return_value=b"app"
   with patch.object(fixtures.host,"ASSET_ROOT",root),patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"bind_address":"127.0.0.1","port":18081}),patch.object(fixtures.host.http.client,"HTTPConnection",return_value=connection) as factory:
    fixtures.host.Runner().verify_ui()
   factory.assert_called_once_with("127.0.0.1",18081,timeout=10)

 def test_ui_verification_retries_a_slow_app_before_failing(self):
  """12-18: one 10 s timeout from an app still warming up left release 63689b49 uncertain."""
  from unittest.mock import Mock
  import socket
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);entry=root/"current/v3/web/index.html";entry.parent.mkdir(parents=True);entry.write_bytes(b"app")
   slow=Mock();slow.getresponse.side_effect=socket.timeout("timed out")
   good=Mock();response=good.getresponse.return_value;response.status=200;response.read.return_value=b"app"
   with patch.object(fixtures.host,"ASSET_ROOT",root),patch.object(fixtures.host.time,"sleep"),patch.object(fixtures.host.http.client,"HTTPConnection",side_effect=[slow,slow,good]):
    fixtures.host.Runner().verify_ui()
   always=Mock();always.getresponse.side_effect=socket.timeout("timed out")
   with patch.object(fixtures.host,"ASSET_ROOT",root),patch.object(fixtures.host.time,"sleep"),patch.object(fixtures.host,"UI_VERIFY_ATTEMPTS",3),patch.object(fixtures.host.http.client,"HTTPConnection",return_value=always) as factory:
    with self.assertRaises(OSError):fixtures.host.Runner().verify_ui()
   self.assertEqual(factory.call_count,3)

class HostSourceReleaseTests(unittest.TestCase):
 def test_application_changes_and_app_callers_cannot_skip_image_build(self):
  with tempfile.TemporaryDirectory() as temporary:
   broker=fixtures.host.Broker(Path(temporary)/"jobs",fixtures.FakeRunner())
   try:
    for path in ("v3/src/app.rs","v3/sandbox.py","v3/build-service/production.py","v3/build-service/deploy.py","v3/abilities/catalog.json"):
     self.assertFalse(broker.host_source_only([path],b"unused",{"local_caller":True}))
    self.assertFalse(broker.host_source_only(["v3/build-service/host.py"],b"unused",{}))
   finally:broker.shutdown()
 def test_installed_host_must_match_candidate(self):
  import os,tarfile,io
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);host=root/"host.py";host.write_bytes(b"installed host");host.chmod(0o644)
   blob=io.BytesIO()
   with tarfile.open(fileobj=blob,mode="w") as archive:
    item=tarfile.TarInfo("v3/build-service/host.py");item.size=len(b"candidate host");item.mode=0o644;archive.addfile(item,io.BytesIO(b"candidate host"))
   broker=fixtures.host.Broker(root/"jobs",fixtures.FakeRunner())
   try:
    with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"service_dir":str(root)}),patch.object(fixtures.host,"context_digest",return_value=("f"*64,{})):
     if os.getuid()==0:self.assertFalse(broker.host_source_only(["v3/build-service/host.py"],blob.getvalue(),{"local_caller":True}))
     else:
      with self.assertRaises(PermissionError):broker.host_source_only(["v3/build-service/host.py"],blob.getvalue(),{"local_caller":True})
   finally:broker.shutdown()

class InstalledWorkspacePublicationTests(unittest.TestCase):
 def test_workspace_publication_requires_exact_protected_code(self):
  import types
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);(root/"host.py").write_bytes(b"host");(root/"workspace.py").write_bytes(b"workspace")
   blob=fixtures.context(extra={"v3/build-service/host.py":"host","v3/build-service/workspace.py":"workspace"})
   broker=fixtures.host.Broker(root/"jobs",fixtures.FakeRunner());changed=["v3/build-service/workspace.py","v3/tests/test_admin_workspace.py"]
   protected=types.SimpleNamespace(st_mode=0o100644,st_uid=0,st_nlink=1)
   try:
    with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"service_dir":str(root)}),patch.object(fixtures.host.os,"fstat",return_value=protected):
     self.assertTrue(broker.host_source_only(changed,blob,{"local_caller":True}))
     self.assertFalse(broker.host_source_only(changed,blob,{}))
     # An administrator session publishes the installed bytes too; other sessions never.
     self.assertTrue(broker.host_source_only(changed,blob,{"administrator":True}))
     self.assertFalse(broker.host_source_only(changed,blob,{"administrator":False}))
     self.assertFalse(broker.host_source_only(changed+["v3/sandbox.py"],blob,{"local_caller":True}))
     # 12-21: a broker change's own docs page stays in the host lane; docs alone do not. A docs folder's page counts too (#854).
     self.assertTrue(broker.host_source_only(changed+["v3/docs/host-administrator.md"],blob,{"local_caller":True}))
     self.assertFalse(broker.host_source_only(["v3/docs/host-administrator.md"],blob,{"local_caller":True}))
     self.assertTrue(broker.host_source_only(changed+["v3/docs/build-audit/records.md"],blob,{"local_caller":True}))
     (root/"workspace.py").write_bytes(b"different")
     self.assertFalse(broker.host_source_only(changed,blob,{"local_caller":True}))
     self.assertFalse(broker.host_source_only(changed,blob,{"administrator":True}))
     # A module that was never installed is not installed code: refused, not a crash.
     (root/"workspace.py").unlink()
     self.assertFalse(broker.host_source_only(changed,blob,{"local_caller":True}))
   finally:broker.shutdown()

 def test_new_python_test_file_keeps_an_installed_broker_change_in_the_host_lane(self):
  # Release 1b399552 (host.py plus a new tests/test_task_owner_ledger.py) left the lane and compiled plugins.
  import types
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);(root/"host.py").write_bytes(b"host")
   blob=fixtures.context(extra={"v3/build-service/host.py":"host"})
   broker=fixtures.host.Broker(root/"jobs",fixtures.FakeRunner())
   protected=types.SimpleNamespace(st_mode=0o100644,st_uid=0,st_nlink=1)
   try:
    with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"service_dir":str(root)}),patch.object(fixtures.host.os,"fstat",return_value=protected):
     self.assertTrue(broker.host_source_only(["v3/build-service/host.py","v3/tests/test_task_owner_ledger.py"],blob,{"administrator":True}))
     self.assertTrue(broker.in_host_scope("v3/tests/test_task_owner_ledger.py"))
     # Only top-level Python test modules: fixtures, other test assets and app files still build.
     for path in ("v3/tests/fixtures/data.py","v3/tests/test_x.json","v3/tests/sub/test_x.py","v3/src/test_x.py"):
      self.assertFalse(broker.in_host_scope(path),path)
     self.assertFalse(broker.host_source_only(["v3/build-service/host.py","v3/tests/fixtures/data.py"],blob,{"administrator":True}))
   finally:broker.shutdown()

class InstalledOwnershipPublicationTests(unittest.TestCase):
 def test_changed_ownership_requires_exact_protected_executable(self):
  """A broker-only ownership update requires installed bytes and cannot admit application changes."""
  import os
  from types import SimpleNamespace
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);(root/"host.py").write_bytes(b"installed host");(root/"ownership.py").write_bytes(b"installed ownership")
   broker=fixtures.host.Broker(root/"jobs",fixtures.FakeRunner())
   protected=SimpleNamespace(st_mode=0o100644,st_uid=0,st_nlink=1)
   def identity(fd):
    """Supply root-owned inode metadata to exercise the installed-byte gate."""
    return protected
   blob=fixtures.context(extra={"v3/build-service/host.py":"installed host","v3/build-service/ownership.py":"installed ownership"})
   changed=["v3/build-service/ownership.py","v3/tests/test_scheduler_ownership.py"]
   try:
    with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"service_dir":str(root)}),patch.object(fixtures.host.os,"fstat",side_effect=identity):
     self.assertTrue(broker.host_source_only(changed,blob,{"local_caller":True}))
     (root/"ownership.py").write_bytes(b"different installed bytes")
     self.assertFalse(broker.host_source_only(changed,blob,{"local_caller":True}))
     self.assertFalse(broker.host_source_only(changed,blob,{}))
     self.assertFalse(broker.host_source_only(changed+["v3/sandbox.py"],blob,{"local_caller":True}))
   finally:broker.shutdown()


class DashboardHistoryTests(unittest.TestCase):
 def test_administrator_feed_includes_all_notices_and_builds(self):
  fixture=fixtures.BuildTests();fixture.setUp()
  try:
   broker=fixture.broker
   for index in range(65):
    key=f"{index:064x}"
    broker.work[key]={"task_id":f"retained-{index}","user_id":"codex-local",
     "workspace":fixture.workspace,"status":"open","created_at":time.time()-90000}
    broker.work_activity[key]=broker._work_content(broker.work[key])
   for index in range(35):
    job_id=str(uuid.uuid4())
    broker.jobs[job_id]={"job_id":job_id,"status":"completed","phase":"finished",
     "operation":"build_deploy","created_at":index,"user_id":"codex-local",
     "workspace":fixture.workspace,"access_fingerprint":"f"*64,
     "compiler_checkpoint":{"fixture":"x"*100000}}
   trusted={"user_id":"admin","administrator":True,"session_id":"00000000-0000-0000-0000-000000000000",
    "lease_until":time.time()+30,"access_fingerprint":"a"*64}
   result=fixture.call("v3_build_dashboard",trusted=trusted,workspace=trusted["session_id"])
   self.assertEqual(result["leftover_total"],65)
   self.assertEqual(len(result["leftovers"]),65)
   # The newest three finished releases, then a light index of the next thirty (host.dashboard_selection).
   self.assertEqual([job["created_at"] for job in result["jobs"]],[34,33,32])
   self.assertEqual([row["created_at"] for row in result["older"]],list(range(31,1,-1)))
   self.assertNotIn("access_fingerprint",json.dumps(result))
   self.assertNotIn("compiler_checkpoint",json.dumps(result))
   self.assertLess(len(json.dumps(result)),256*1024)
   with self.assertRaises(PermissionError):fixture.call("v3_build_dashboard")
  finally:fixture.tearDown()


class CodebasePublicationMetadataTests(unittest.TestCase):
 def test_worker_capability_probe_envelopes_are_fenced(self):
  runner=fixtures.host.Runner()
  runner.inspect=lambda name:{"Mounts":[{"Destination":"/opt/v3/assets","Source":str(fixtures.host.ASSET_ROOT),"RW":False}],"Config":{"Env":["V3_UI_ROOT=/opt/v3/assets/current/v3/ui"]}}
  probes=((runner.plugin_hot_swappable,"plugin-protocol",{"protocol":1,"catalog":1,"dispatch":1}),)
  for probe,request_id,output in probes:
   def command(argv,**kwargs):
    self.assertIn("'version':2",argv[-1])
    self.assertIn(request_id,argv[-1])
    self.assertTrue(kwargs.get("private_raw"))
    compile(argv[-1],"<worker capability probe>","exec")
    return json.dumps({"version":2,"id":request_id,"result":{"status":"success","output":output}})
   with patch.object(runner,"command",side_effect=command)as called:
    self.assertTrue(probe())
   # Stream D1: asked first as the app with the worker's group, which a D1 worker requires.
   self.assertEqual(str(fixtures.host.CONFIG["app_uid"])+":"+str(fixtures.host.WORK_GID),called.call_args_list[0].args[0][3])
   # A release from before D1 refuses that identity; the app identity alone is tried next.
   replies=[RuntimeError("permission denied"),json.dumps({"version":2,"id":request_id,"result":{"status":"success","output":output}})]
   with patch.object(runner,"command",side_effect=replies)as called:
    self.assertTrue(probe())
   self.assertEqual(str(fixtures.host.CONFIG["app_uid"]),called.call_args_list[1].args[0][3])
   for invalid in ({"status":"success","output":output},{"version":1,"id":request_id,"result":{"status":"success","output":output}},{"version":2,"id":"wrong-id","result":{"status":"success","output":output}},{"version":2,"id":request_id,"result":{"status":"success","output":{}}}):
    with patch.object(runner,"command",return_value=json.dumps(invalid)):
     self.assertFalse(probe())
 def test_foundation_catalog_validation_uses_tested_candidate_engine(self):
  from unittest.mock import Mock
  from types import SimpleNamespace
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);job=str(uuid.uuid4());(root/"releases"/job).mkdir(parents=True)
   runner=fixtures.host.Runner();runner.inspect=Mock(return_value={"Image":"sha256:old-engine"})
   runner.job_context=SimpleNamespace(job={"operation":"build_deploy","images":{"api":"sha256:tested-candidate"}})
   runner.command=Mock(side_effect=[json.dumps({"catalog_version":"f"*64}),"syntax valid"])
   with patch.object(fixtures.host,"ASSET_ROOT",root):
    runner.validate_ui(job,["v3/config/prompts.json"])
   args=runner.command.call_args_list[0].args[0]
   self.assertIn("sha256:tested-candidate",args)
   self.assertNotIn("sha256:old-engine",args)
   self.assertEqual(args[-1],"--validate-assets=/candidate/v3")


 def test_live_file_release_runs_the_app_configuration_validator(self):
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);job=str(uuid.uuid4());(root/"releases"/job/"v3").mkdir(parents=True)
   (root/"releases"/job/"v3/live-files.json").write_text(json.dumps({"version":1,"files":["crates/modules/context/*.json"]}))
   runner=fixtures.host.Runner();runner.inspect=Mock(return_value={"Image":"sha256:retained-runtime"})
   runner.command=Mock(side_effect=[json.dumps({"catalog_version":"f"*64}),"syntax valid"])
   with patch.object(fixtures.host,"ASSET_ROOT",root):
    runner.validate_ui(job,["v3/crates/modules/context/policy.json"])
   args=runner.command.call_args_list[0].args[0]
   self.assertIn("sha256:retained-runtime",args)
   self.assertEqual(args[-1],"--validate-assets=/candidate/v3")
   # Relative live-file reads (gate manifests, providers) resolve to the candidate.
   self.assertIn("type=bind,src="+str(root/"releases"/job/"v3")+",dst=/code,readonly",args)

 def test_asset_only_release_compares_tool_schemas_with_the_live_publication(self):
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);job=str(uuid.uuid4());(root/"releases"/job/"v3/abilities").mkdir(parents=True)
   live=root/"releases"/"live";(live/"v3/abilities").mkdir(parents=True);(root/"current").symlink_to(live)
   runner=fixtures.host.Runner();runner.inspect=Mock(return_value={"Image":"sha256:retained-runtime"})
   for baseline in (True,False):
    runner.command=Mock(side_effect=[json.dumps({"catalog_version":"f"*64}),"syntax valid"])
    with patch.object(fixtures.host,"ASSET_ROOT",root):
     runner.validate_ui(job,["v3/abilities/Core/base/tools/calculate/calculate.tool.json"],baseline=baseline)
    args=runner.command.call_args_list[0].args[0]
    mount="type=bind,src="+str((live/"v3").resolve())+",dst=/baseline/v3,readonly"
    # Only an asset-only release, which ships no Rust code, is held to the live schemas.
    self.assertEqual(mount in args,baseline)
    self.assertEqual(args[-1],"--validate-baseline=/baseline/v3"if baseline else"--validate-assets=/candidate/v3")


 def test_catalog_validation_allows_slow_containers_but_still_fails_on_timeout(self):
  # Release e941fee3 failed when a busy disk made validation exceed 30 s.
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory() as temporary:
   root=Path(temporary);job=str(uuid.uuid4());(root/"releases"/job).mkdir(parents=True)
   runner=fixtures.host.Runner();runner.inspect=Mock(return_value={"Image":"sha256:retained-runtime"})
   def slow(seconds):
    outputs=iter([json.dumps({"catalog_version":"f"*64}),"syntax valid"])
    def command(args,timeout=None,**_):
     if seconds>timeout:raise TimeoutError("fixed build task timeout after %ds"%timeout)
     return next(outputs)
    return command
   with patch.object(fixtures.host,"ASSET_ROOT",root):
    runner.command=Mock(side_effect=slow(45))
    runner.validate_ui(job,["v3/config/prompts.json"])
    self.assertEqual([c.kwargs["timeout"]for c in runner.command.call_args_list],[120,120])
    runner.command=Mock(side_effect=slow(121))
    with self.assertRaises(TimeoutError):runner.validate_ui(job,["v3/config/prompts.json"])


# The Administrator pack is optional; the core app builds and tests without it.
# Abilities moved from plugins/abilities to the checkout root.
ABILITIES=next((p for p in (Path(__file__).resolve().parents[1]/"abilities",Path(__file__).resolve().parents[1]/"plugins/abilities")if p.is_dir()),Path(__file__).resolve().parents[1]/"abilities")
ADMINISTRATOR_PACK=(ABILITIES/"Administrator").is_dir()


class CodebaseRegisteredGuidanceTests(unittest.TestCase):
 @unittest.skipUnless(ADMINISTRATOR_PACK,"needs the Administrator pack")
 def test_every_installed_selectable_skill_has_an_independent_lane(self):
  folder=ABILITIES/"Administrator/codebase_admin/skills"
  paths=list(folder.glob("*.skill.md"))
  self.assertGreaterEqual(len(paths),4)
  for path in paths:
   self.assertTrue(fixtures.host.ability_asset_path("v3/"+ABILITIES.relative_to(Path(__file__).resolve().parents[1]).as_posix()+"/Administrator/codebase_admin/skills/"+path.name),path.name)


class PluginCompilationConcurrencyTests(unittest.TestCase):
 def test_independent_compilers_overlap_and_publications_serialize(self):
  """Exercise the actual hot-release lock boundary with two bounded compiler barriers."""
  import concurrent.futures,threading
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);runner=fixtures.FakeRunner();broker=fixtures.host.Broker(root/"jobs",runner)
   broker.scheduler.mode="enforce"
   lock=threading.Lock();entered=set();compiled=set();both=threading.Event();published=[]
   active=[0];maximum=[0]
   jobs=[{"job_id":str(uuid.uuid4()),"operation":"plugin_deploy","status":"running",
      "lease_until":time.time()+120,"created_at":time.time(),"release_root":str(root/str(i))}
      for i in range(2)]
   for job in jobs:broker.jobs[job["job_id"]]=job
   def compile_package(job_id,source_root=None):
    """Wait for both independent compilers, then model a verified artifact cache hit."""
    with lock:
     if job_id in compiled:return []
     entered.add(job_id)
     if len(entered)==2:both.set()
    if not both.wait(2):raise TimeoutError("Publication lock prevented independent compilation")
    with lock:compiled.add(job_id)
    return []
   def publish(job,blob):
    """Revalidation hits the cache while the actual publication mutex remains exclusive."""
    compile_package(job["job_id"])
    with lock:active[0]+=1;maximum[0]=max(maximum[0],active[0])
    try:time.sleep(.02);published.append(job["job_id"])
    finally:
     with lock:active[0]-=1
   try:
    with patch.object(runner,"build_ability_artifacts",create=True,side_effect=compile_package),patch.object(broker,"_run_ui_hot_locked",side_effect=publish):
     with concurrent.futures.ThreadPoolExecutor(max_workers=2)as pool:
      futures=[pool.submit(broker._run_ui_hot,job,b"frozen source")for job in jobs]
      for future in futures:future.result(timeout=4)
    self.assertEqual(entered,{job["job_id"]for job in jobs})
    self.assertEqual(set(published),entered);self.assertEqual(maximum[0],1)
   finally:broker.shutdown()


class PluginStagingRebaseTests(unittest.TestCase):
 def test_hot_plugin_stages_only_after_publication_rebase(self):
  """Run the broker entry point against the real immutable stager after another plugin publishes."""
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);runner=fixtures.FakeRunner();runner.hot_assets=True
   broker=fixtures.host.Broker(root/"jobs",runner);broker.scheduler.mode="enforce"
   original=fixtures.context(extra={"v3/web/index.html":"entry","v3/abilities/Developer/probe/probe.skill.md":"beta"})
   rebased=fixtures.context(extra={"v3/web/index.html":"entry","v3/abilities/Developer/probe/probe.skill.md":"beta","v3/abilities/Developer/other/other.skill.md":"alpha"})
   job={"job_id":str(uuid.uuid4()),"operation":"plugin_deploy","status":"queued",
        "lease_until":time.time()+120,"created_at":time.time(),"release_root":str(root/"frozen"),"inputs_sha256":fixtures.host.context_digest(original)[0]}
   broker.jobs[job["job_id"]]=job;compile_roots=[]
   def compile_package(job_id,source_root=None):
    """Record the source passed to compilation without executing a candidate tool."""
    compile_roots.append(source_root);return []
   def stage(blob,job_id):
    """Use production immutable staging so an early original candidate cannot be overwritten."""
    return fixtures.host.release.stage_assets(root/"assets",job_id,blob,fixtures.host.context_digest)
   def publish(value,blob):
    """Model a current publication rebase, then exercise the actual staging contract."""
    stage(rebased,value["job_id"]);value.update(status="completed",phase="finished")
   try:
    with patch.object(broker,"_batch_lease"),patch.object(runner,"plugin_hot_swappable",create=True,return_value=True),patch.object(runner,"stage_assets",side_effect=stage),patch.object(runner,"build_ability_artifacts",create=True,side_effect=compile_package),patch.object(broker,"_run_ui_hot_locked",side_effect=publish):
     broker._run(job,original)
    self.assertEqual(job["status"],"completed",job.get("reason"))
    self.assertEqual(compile_roots,[Path(job["release_root"])])
    frozen=fixtures.host.release.snapshot(root/"assets/releases"/job["job_id"],("v3","ui"),fixtures.host.context_digest)
    self.assertEqual(fixtures.host.context_digest(frozen)[0],fixtures.host.context_digest(rebased)[0])
   finally:broker.shutdown()


class PackagingStreamTests(unittest.TestCase):
 def test_fixed_command_accepts_bounded_file_stream(self):
  """The broker feeds a disk stream without retaining its entire packaging tar in memory."""
  import io
  runner=fixtures.host.Runner()
  result=runner.command(["python3","-I","-c","import sys; print(len(sys.stdin.buffer.read()))"],
      stdin=io.BytesIO(b"x"*(2*1024*1024)),timeout=10)
  self.assertEqual(result.strip(),str(2*1024*1024))

class DocumentationHotRoutingTests(unittest.TestCase):
 """Exercise actual isolated finish routing with production compiler attestations."""
 def setUp(self):
  fixtures.BuildTests.setUp(self)
  # Live admission enforces ownership, which runs Scheduler.components on every apply and finish (12-23: in observe
  # these tests could not see that it read the installed manifest and refused the finish when it was unreadable).
  self.broker.scheduler.mode="enforce"
 tearDown=fixtures.BuildTests.tearDown
 call=fixtures.BuildTests.call
 wait=fixtures.BuildTests.wait
 def route(self,extra=None,attestation=True,ledger=True):
  """Classify a leaf implementation, descriptor, UI and ledger candidate through the broker."""
  if getattr(self,"_route_started",False):self.tearDown();self.setUp()
  self._route_started=True
  self.runner.blob=fixtures.context(extra={"v3/plugins/engine/context-assembly/component.json":"{}"})
  if attestation is True:self.runner.core_compile_inputs=lambda:{"v3/src/main.rs","v3/crates/context-contracts/src/lib.rs"}
  elif attestation is False:self.runner.core_compile_inputs=lambda:(_ for _ in()).throw(ValueError("unknown installed manifest"))
  elif attestation is not None:self.runner.core_compile_inputs=lambda:attestation
  task=self.call("v3_build_work",{"action":"begin","task_id":"docs-routing-"+uuid.uuid4().hex,"summary":"Leaf plus ordinary ledger","mode":"isolated"})
  paths={"crates/context-assembly/src/lib.rs":"leaf","plugins/engine/context-assembly/component.json":"{\"updated\":true}","ui/catalog.css":"body{}","docs/engine-modularization.md":"ledger",**(extra or {})}
  if not ledger:paths.pop("docs/engine-modularization.md")
  for name,body in paths.items():
   path=Path(task["workspace_path"])/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text(body)
  digest=self.call("v3_build_work",{"action":"status","task_id":task["task_id"]})["own"][0]["workspace_inputs_sha256"]
  result=self.call("v3_build_work",{"action":"finish","task_id":task["task_id"],"expected_inputs_sha256":digest})
  return self.wait(result)["operation"]
 def test_leaf_descriptor_ui_and_ledger_publish_without_core_build(self):
  """The exact four changed categories retain independent engine publication."""
  self.assertEqual(self.route(),"plugin_deploy")
 def test_embedded_ledger_forces_core_build(self):
  """A compiler-declared doc must not be treated as an ordinary asset."""
  self.assertEqual(self.route(attestation={"v3/src/main.rs","v3/docs/engine-modularization.md"}),"build_deploy")
 def test_shared_contract_cargo_and_root_core_require_build(self):
  """Shared contracts and root build inputs never become leaf-only assets."""
  for name in ("crates/context-contracts/src/lib.rs","Cargo.toml","src/main.rs"):
   with self.subTest(name=name):self.assertEqual(self.route(extra={name:"changed"}),"build_deploy")
 def test_absent_unknown_or_unrecognized_attestation_requires_build(self):
  """Missing or unrecognized installed evidence cannot grant documentation publication."""
  for value in (None,False,set(),{"v3/docs/other.md"}):
   with self.subTest(value=value):self.assertEqual(self.route(attestation=value),"build_deploy")
 def test_leaf_without_ledger_requires_known_compiler_attestation(self):
  """A leaf-only candidate cannot bypass unavailable installed compiler evidence."""
  for value in (None,False,set(),{"v3/docs/other.md"}):
   with self.subTest(value=value):self.assertEqual(self.route(attestation=value,ledger=False),"build_deploy")
 def test_installed_docs_inputs_are_normalized_and_retained(self):
  """Absolute and relative compiler paths preserve embedded docs identities."""
  runner=fixtures.host.Runner(source=Path(self.temp.name),snapshot_socket=None)
  runner.command=lambda *a,**kw:"/build/src/main.rs\n/build/docs/../docs/engine-modularization.md\ndocs/other.md\n"
  self.assertEqual(runner.core_compile_inputs(),{"v3/src/main.rs","v3/docs/engine-modularization.md","v3/docs/other.md"})

class ReleaseClaimsBrokerTests(unittest.TestCase):
 setUp=MaintenanceTests.setUp
 tearDown=MaintenanceTests.tearDown
 call=MaintenanceTests.call
 def test_release_preserves_draft_and_retry_repairs_registry(self):
  import hashlib
  self.call("v3_build_work",{"action":"begin","task_id":"release-fixture","summary":"Release fixture","mode":"isolated"})
  key=hashlib.sha256(fixtures.host.canonical([self.trusted["user_id"],self.sid,"release-fixture"])).hexdigest()
  item=self.broker.work[key];store=self.broker.scheduler.store
  owner=self.broker.scheduler.owner(self.trusted,self.sid);value=store.get(key)
  a=store.acquire(key,owner,value["revision"],value["epoch"],["module:engine","module:broker"],"fixture-acquire")["task"]
  args={"action":"release_claims","task_id":"release-fixture","scopes":["module:engine"],"reason":"Defer checks","request_id":"fixture-release","expected_revision":a["revision"],"expected_epoch":a["epoch"]}
  self.broker.jobs["fixture-active"]={"ownership_id":key,"status":"running"}
  with self.assertRaisesRegex(ValueError,"execution"):self.call("build_work",args)
  self.assertIsNone(self.broker.scheduler.pending(key))
  self.broker.jobs.pop("fixture-active")
  with patch.object(self.broker,"_save_work",side_effect=OSError("injected save failure")):
   with self.assertRaises(OSError):self.call("build_work",args)
  r=self.call("build_work",args);self.assertEqual(r["scopes"],["module:broker"])
  self.assertEqual(self.call("build_work",args),r);self.assertEqual(item["ownership_epoch"],r["epoch"])
  self.assertTrue(Path(item["workspace_path"]).is_dir())
  with self.assertRaisesRegex(ValueError,"reused"):
   self.call("build_work",{**args,"reason":"Different payload"})


 def test_frozen_release_retains_promotion_and_epoch(self):
  import hashlib
  self.call("v3_build_work",{"action":"begin","task_id":"frozen-release-fixture","summary":"Frozen fixture","mode":"isolated"})
  key=hashlib.sha256(fixtures.host.canonical([self.trusted["user_id"],self.sid,"frozen-release-fixture"])).hexdigest()
  item=self.broker.work[key];store=self.broker.scheduler.store;owner=self.broker.scheduler.owner(self.trusted,self.sid)
  value=store.get(key)
  value=store.acquire(key,owner,value["revision"],value["epoch"],["module:broker","module:general","path:src/fixture.rs"],"frozen-acquire")["task"]
  identity=str(uuid.uuid4());blob=self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent)
  folder=self.state/identity;folder.mkdir();(folder/"candidate.tar").write_bytes(blob)
  item.update(status="closed",job_id=identity)
  job={"job_id":identity,"ownership_id":key,"ownership_epoch":value["epoch"],"source_generation":value["generation"],"inputs_sha256":self.broker.scheduler_digest(blob),"user_id":self.trusted["user_id"],"workspace":self.sid,"status":"running","created_at":time.time(),"operation":"build_deploy","changed_paths":["v3/src/fixture.rs"]}
  self.broker.jobs[identity]=job
  args={"action":"release_claims","task_id":item["task_id"],"scopes":["module:broker"],"reason":"Yield completed broker editing","request_id":"frozen-release","expected_revision":value["revision"],"expected_epoch":value["epoch"],"frozen_job_id":identity}
  with patch.object(self.broker,"_start_next"):
   result=self.call("build_work",args)
  self.assertEqual(result["epoch"],value["epoch"])
  self.assertEqual(result["scopes"],["module:general","path:src/fixture.rs"])
  self.assertEqual(self.call("build_work",args),result)
  self.broker.scheduler.assert_job(job)
  args.update(scopes=["module:general"],request_id="reject-promotion-release",expected_revision=result["revision"])
  with self.assertRaisesRegex(ValueError,"promotion"):self.call("build_work",args)
  self.assertIsNone(self.broker.scheduler.pending(key))

 def test_tree_inputs_digest_reuses_only_unchanged_trees(self):
  import hashlib
  self.call("v3_build_work",{"action":"begin","task_id":"tree-digest-fixture","summary":"Digest fixture","mode":"isolated"})
  key=hashlib.sha256(fixtures.host.canonical([self.trusted["user_id"],self.sid,"tree-digest-fixture"])).hexdigest()
  root=self.broker.work_dir/"trees"/key;first=self.broker._tree_inputs_digest(root)
  self.assertEqual(self.broker._tree_inputs_digest(root),first)
  source=Path(self.broker.work[key]["workspace_path"])/"src"/"digest_fixture.rs";source.parent.mkdir(parents=True,exist_ok=True);source.write_text("fn changed() {}\n")
  self.assertNotEqual(self.broker._tree_inputs_digest(root),first)

 def test_legacy_pending_release_rejects_active_job_terminally(self):
  import hashlib
  self.call("v3_build_work",{"action":"begin","task_id":"legacy-release-fixture","summary":"Legacy fixture","mode":"isolated"})
  key=hashlib.sha256(fixtures.host.canonical([self.trusted["user_id"],self.sid,"legacy-release-fixture"])).hexdigest()
  item=self.broker.work[key];store=self.broker.scheduler.store;owner=self.broker.scheduler.owner(self.trusted,self.sid)
  value=store.get(key);value=store.acquire(key,owner,value["revision"],value["epoch"],["module:broker"],"legacy-acquire")["task"]
  args={"action":"release_claims","task_id":item["task_id"],"scopes":["module:broker"],"reason":"Legacy release retry","request_id":"legacy-release","expected_revision":value["revision"],"expected_epoch":value["epoch"]}
  path=self.broker.scheduler.journal_path(owner,args["request_id"],"release-"+key)
  self.broker.scheduler.write_record(path,{"digest":hashlib.sha256(fixtures.host.canonical(args)).hexdigest(),"state":"pending","task_key":key,"request_id":args["request_id"]})
  self.broker.jobs["active"]={"ownership_id":key,"status":"running"}
  with self.assertRaisesRegex(ValueError,"execution"):self.call("build_work",args)
  self.assertIsNone(self.broker.scheduler.pending(key))
  self.assertEqual(json.loads(path.read_text())["state"],"rejected")
  self.assertEqual(store.get(key)["scopes"],["module:broker"])


class UIRuntimeRetentionTests(unittest.TestCase):
 def fixture(self):
  """Model Docker identity and creation flags without invoking an application container."""
  runner=fixtures.host.Runner.__new__(fixtures.host.Runner);calls=[];store={};image="sha256:"+"d"*64
  def inspect(name):
   if name not in store:raise RuntimeError("missing holder")
   return json.loads(json.dumps(store[name]))
  def command(args,**kw):
   calls.append(args)
   if args[:3]==["docker","image","inspect"]:return image
   if args[:2]==["docker","inspect"]:return json.dumps([inspect(args[2])])
   if args[:2]==["docker","ps"]:return "\n".join(v["Id"]for v in store.values())
   if args[:2]==["docker","create"]:
    def option(name):return args[args.index(name)+1]
    labels=dict(args[n+1].split("=",1)for n,v in enumerate(args)if v=="--label")
    store[option("--name")]={"Id":"a"*64,"Image":image,"Mounts":[],"State":{"Status":"created","Pid":0},"Config":{"Labels":labels,"Entrypoint":[option("--entrypoint")],"Cmd":args[-1:],"User":option("--user")},"HostConfig":{"NetworkMode":option("--network"),"ReadonlyRootfs":"--read-only"in args,"Memory":int(option("--memory")[:-1])*1024**2,"MemorySwap":int(option("--memory-swap")[:-1])*1024**2,"NanoCpus":int(float(option("--cpus"))*10**9),"PidsLimit":int(option("--pids-limit")),"CapDrop":[option("--cap-drop")],"SecurityOpt":[option("--security-opt")],"RestartPolicy":{"Name":option("--restart")}}}
   elif args[:2]==["docker","start"]:store[args[2]]["State"]={"Status":"running","Pid":4321}
   else:raise AssertionError("Unexpected Docker operation")
   return ""
  runner.command=command
  def application_inspect(_name):raise AssertionError("Retention must not broaden the application-only inspection boundary")
  runner.inspect=application_inspect
  return runner,calls,store,image
 def test_running_holder_is_bounded_isolated_and_reused(self):
  runner,calls,store,image=self.fixture();first=runner.retain_ui_test_runtime(image,"e"*64);second=runner.retain_ui_test_runtime(image,"e"*64)
  self.assertFalse(first["reused"]);self.assertTrue(second["reused"]);self.assertEqual(first["container_id"],second["container_id"])
  self.assertEqual(sum(c[:2]==["docker","create"]for c in calls),1);self.assertEqual(sum(c[:2]==["docker","start"]for c in calls),1)
  self.assertEqual(first["memory_max"],33554432);self.assertEqual(first["swap_max"],0);self.assertEqual(first["cpu_limit"],0.01)
  self.assertEqual(store[first["container"]]["Config"]["Entrypoint"],["sleep"])
 def test_changed_existing_holder_is_rejected_without_mutating_it(self):
  runner,calls,store,image=self.fixture();first=runner.retain_ui_test_runtime(image,"e"*64);store[first["container"]]["HostConfig"]["Privileged"]=True
  mutations=sum(c[1]in {"create","start"}for c in calls)
  with self.assertRaisesRegex(ValueError,"identity or budget"):runner.retain_ui_test_runtime(image,"e"*64)
  self.assertEqual(sum(c[1]in {"create","start"}for c in calls),mutations)
 def test_mutable_image_reference_is_rejected_before_docker(self):
  runner,calls,_store,_image=self.fixture()
  with self.assertRaisesRegex(ValueError,"Pinned"):runner.retain_ui_test_runtime("node:latest","e"*64)
  self.assertEqual(calls,[])

 def test_at_most_two_runtime_versions_can_be_retained(self):
  runner,calls,store,image=self.fixture();runner.retain_ui_test_runtime(image,"e"*64);runner.retain_ui_test_runtime(image,"f"*64)
  with self.assertRaisesRegex(ValueError,"third version"):runner.retain_ui_test_runtime(image,"b"*64)
  self.assertEqual(len(store),2)


class RollbackPatchModeTests(unittest.TestCase):
 def test_acl_modes_preserve_git_executable_identity_and_apply(self):
  import subprocess,stat,os
  # git apply rewrites the file with the process umask; pin it so the test never depends on the host's.
  old=os.umask(0o002);self.addCleanup(os.umask,old)
  raw="diff --git a/probe.css b/probe.css\nold mode 100775\nnew mode 100774\n--- a/probe.css\n+++ b/probe.css\n@@ -1,2 +1 @@\n alpha\n-beta\n"
  patch=fixtures.host.checked_git_modes(raw)
  self.assertNotIn("old mode",patch);self.assertNotIn("new mode",patch)
  with tempfile.TemporaryDirectory()as temporary:
   path=Path(temporary)/"probe.css";path.write_text("alpha\nbeta\n");path.chmod(0o775)
   subprocess.run(["git","apply","--check","-"],input=patch.encode(),cwd=temporary,check=True,capture_output=True)
   subprocess.run(["git","apply","-"],input=patch.encode(),cwd=temporary,check=True,capture_output=True)
   self.assertEqual(path.read_text(),"alpha\n");self.assertEqual(stat.S_IMODE(path.stat().st_mode),0o775)
 def test_executable_transitions_new_and_deleted_modes_are_canonical(self):
  value=fixtures.host.checked_git_modes("old mode 100775\nnew mode 100664\nnew file mode 100664\ndeleted file mode 100775\n")
  self.assertEqual(value,"old mode 100755\nnew mode 100644\nnew file mode 100644\ndeleted file mode 100755\n")
 def test_invalid_or_unpaired_modes_fail_closed(self):
  for value in ["new mode 100755\n","old mode 100755\n","new file mode 104755\n","deleted file mode 120777\n"]:
   with self.subTest(value=value),self.assertRaises(ValueError):fixtures.host.checked_git_modes(value)

class RollbackModeDispatchTests(unittest.TestCase):
 setUp=fixtures.BuildTests.setUp
 tearDown=fixtures.BuildTests.tearDown
 call=fixtures.BuildTests.call
 def test_public_operator_preview_translates_modes_without_changing_bindings(self):
  raw={"patch":"old mode 100775\nnew mode 100774\ncontent\n","expected_inputs_sha256":"f"*64,"changed_paths":["v3/ui/probe.css"]}
  with patch.object(self.broker.ui_publication,"rollback_preview",return_value=raw):
   result=self.call("build_work",{"action":"ui_rollback_preview","task_id":"mode-fixture","release_job_id":str(uuid.uuid4())})
  self.assertEqual(result,{**raw,"patch":"content\n"});self.assertTrue(raw["patch"].startswith("old mode"))


class SuccessorRecoveryTests(unittest.TestCase):
    """Terminal proposal imports use real source receipts and independent destination claims."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    write=_base.write

    def proposal(self,yield_claims=True):
        item=self.begin("old-proposal-task")
        self.write(item,"README.md","proposal\n")
        tree=Path(item["workspace_path"]).parent
        blob=self.broker.scheduler_task_snapshot(tree)
        job_id=str(uuid.uuid4());folder=self.broker.state/job_id;folder.mkdir()
        (folder/"task.tar").write_bytes(blob)
        value=self.broker.scheduler.store.get(item["key"])
        job={"job_id":job_id,"task_id":item["task_id"],"user_id":item["user_id"],
            "workspace":self.workspace,"status":"failed","effects_started":False,
            "source_generation":value["generation"],"isolated":True,"request_key":job_id}
        self.broker.jobs[job_id]=job;item.update(status="closed",job_id=job_id)
        if yield_claims:
            self.broker.scheduler.store.release_scopes(value["id"],value["owner"],value["revision"],value["epoch"],value["scopes"],"fixture yield","yield-fixture-scopes")
        return item,job

    def request(self,job):
        item=self.begin("new-proposal-task")
        tree=Path(item["workspace_path"]).parent
        return item,{"action":"successor_task","task_id":item["task_id"],"source_job_id":job["job_id"],
            "request_id":"successor-fixture-import","expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))}

    def test_import_rebases_preserves_original_and_replays(self):
        original,job=self.proposal();old=Path(original["workspace_path"])/"README.md"
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/later.md":"later\n"})
        item,args=self.request(job);result=self.call("build_work",args)
        self.assertEqual(result["status"],"imported")
        self.assertEqual((Path(item["workspace_path"])/"README.md").read_text(),"proposal\n")
        self.assertEqual((Path(item["workspace_path"])/"docs/later.md").read_text(),"later\n")
        self.assertEqual(old.read_text(),"proposal\n");self.assertEqual(original["status"],"closed")
        self.assertEqual(self.call("build_work",args),result)
        self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertFalse(self.broker.scheduler.store.get(original["key"])["scopes"])
        self.assertEqual(item["successor"]["source_summary"],original["summary"])
        with self.assertRaisesRegex(ValueError,"reused"):
            self.call("build_work",{**args,"expected_inputs_sha256":"0"*64})
        self.assertFalse(self.runner.calls)

    def open_source(self,path="build-service/replacement_probe.py"):
        """An open task with an unreleased edit and its claims; a fresh empty replacement beside it."""
        original=self.begin("old-open-task");self.write(original,path,"draft\n")
        item=self.begin("new-open-task");tree=Path(item["workspace_path"]).parent
        return original,item,{"action":"successor_task","task_id":item["task_id"],"source_task_id":original["task_id"],
            "transfer_claims":True,"request_id":"successor-open-import",
            "expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))}

    def test_open_source_hands_its_draft_and_module_broker_claims_to_the_replacement(self):
        original,item,args=self.open_source();store=self.broker.scheduler.store
        held=store.get(original["key"])["scopes"];self.assertIn("module:broker",held)
        # Neither task names its chat: no proof, refused, nothing moved.
        with self.assertRaisesRegex(PermissionError,"Same-chat proof unavailable"):self.call("build_work",{**args,"request_id":"successor-open-noid"})
        self.assertEqual(store.get(original["key"])["scopes"],held)
        original["provenance"]={"session_id":" "};item["provenance"]={"session_id":""}
        with self.assertRaisesRegex(PermissionError,"Same-chat proof unavailable"):self.call("build_work",{**args,"request_id":"successor-open-blank"})
        self.assertEqual(store.get(original["key"])["scopes"],held);self.assertFalse(store.get(item["key"])["scopes"])
        item.pop("provenance")
        original["provenance"]={"session_id":"this-chat"}
        with self.assertRaisesRegex(PermissionError,"Same-chat proof unavailable"):self.call("build_work",{**args,"request_id":"successor-open-oneid"})
        item["provenance"]={"session_id":"this-chat"}
        result=self.call("build_work",args)
        self.assertEqual(result["status"],"imported")
        self.assertEqual((Path(item["workspace_path"])/"build-service/replacement_probe.py").read_text(),"draft\n")
        self.assertEqual((Path(original["workspace_path"])/"build-service/replacement_probe.py").read_text(),"draft\n")
        self.assertTrue(set(held)<=set(store.get(item["key"])["scopes"]))
        source=store.get(original["key"]);self.assertEqual((source["state"],source["scopes"]),("abandoned",[]))
        self.assertEqual(source["evidence"]["transfer_to"],item["key"]);self.assertEqual(original["status"],"abandoned")
        self.assertEqual(item["successor"]["overlaps"],[]);self.assertEqual(self.call("build_work",args),result)

    def test_open_source_refuses_another_chat_unresolved_job_and_draft_change_moving_nothing(self):
        store=self.broker.scheduler.store
        original,item,args=self.open_source();held=store.get(original["key"])
        original["provenance"]={"session_id":"other-chat"};item["provenance"]={"session_id":"this-chat"}
        with self.assertRaisesRegex(PermissionError,"same chat"):self.call("build_work",args)
        original["provenance"]=dict(item["provenance"])
        self.broker.jobs["queued-x"]={"job_id":"queued-x","task_id":original["task_id"],"user_id":original["user_id"],"workspace":self.workspace,"status":"queued"}
        with self.assertRaisesRegex(ValueError,"job queued-x is queued"):self.call("build_work",{**args,"request_id":"successor-open-2"})
        del self.broker.jobs["queued-x"]
        with self.assertRaisesRegex(PermissionError,"operator"):self.call("build_work",{k:v for k,v in args.items()if k!="transfer_claims"}|{"transfer_claims":"yes"})
        with self.assertRaisesRegex(ValueError,"transfer_claims"):self.call("build_work",{**args,"transfer_claims":False,"request_id":"successor-open-3"})
        # The draft changes after the handover was prepared: refused, nothing moved, source still open.
        write_record=self.broker.scheduler.write_record
        def edit_after(path,record):
            write_record(path,record)
            if record.get("state")=="prepared":(Path(original["workspace_path"])/"build-service/replacement_probe.py").write_text("changed\n")
        with patch.object(self.broker.scheduler,"write_record",side_effect=edit_after):
            with self.assertRaisesRegex(ValueError,"bytes changed"):self.call("build_work",{**args,"request_id":"successor-open-4"})
        self.assertEqual(store.get(original["key"])["scopes"],held["scopes"]);self.assertEqual(original["status"],"open")
        self.assertFalse(store.get(item["key"])["scopes"])

    def test_pending_withdrawal_unblocks_successor_without_reopening_source(self):
        original,job=self.proposal();store=self.broker.scheduler.store
        holder=self.begin("successor-queue-holder");v=store.get(holder["key"])
        store.acquire(v["id"],v["owner"],v["revision"],v["epoch"],["module:engine"],"successor-holder")
        v=store.get(original["key"])
        waiting=store.acquire(v["id"],v["owner"],v["revision"],v["epoch"],["module:engine"],"successor-wait")["task"]
        source=self.broker.scheduler_task_snapshot(Path(original["workspace_path"]).parent)
        item,args=self.request(job)
        with self.assertRaisesRegex(ValueError,"reservations"):self.call("build_work",args)
        result=self.call("build_work",{"action":"clear_pending_requests","task_id":original["task_id"],"expected_revision":waiting["revision"],"expected_epoch":waiting["epoch"],"reason":"Import preserved source","request_id":"successor-withdraw"})
        v=store.get(holder["key"])
        store.release_scopes(v["id"],v["owner"],v["revision"],v["epoch"],v["scopes"],"fixture holder finished","successor-holder-release")
        args["request_id"]="successor-after-withdraw"
        self.assertEqual(self.call("build_work",args)["status"],"imported")
        self.assertEqual(result["generation"],waiting["generation"])
        self.assertEqual(self.broker.scheduler_task_snapshot(Path(original["workspace_path"]).parent),source)
        self.assertEqual(original["status"],"closed")

    def test_same_file_conflict_does_not_claim_or_write(self):
        original,job=self.proposal()
        self.runner.blob=fixtures.context(extra={"v3/README.md":"other writer\n"})
        item,args=self.request(job)
        with self.assertRaisesRegex(ValueError,"source conflict"):self.call("build_work",args)
        self.assertFalse(self.broker.scheduler.store.get(item["key"])["scopes"])
        self.assertEqual((Path(item["workspace_path"])/"README.md").read_text(),"other writer\n")

    def test_atomic_transfer_preserves_closed_source(self):
        original,job=self.proposal(False);item,args=self.request(job);args["transfer_claims"]=True
        held=self.broker.scheduler.store.get(original["key"])
        result=self.call("build_work",args)
        self.assertEqual(result["status"],"imported")
        self.assertEqual(original["status"],"closed")
        source=self.broker.scheduler.store.get(original["key"])
        self.assertEqual(source["state"],"abandoned");self.assertEqual(source["epoch"],held["epoch"]+1)
        self.assertEqual(source["scopes"],[])
        self.assertEqual(set(self.broker.scheduler.store.get(item["key"])["scopes"]),set(held["scopes"]))
        self.assertEqual(self.call("build_work",args),result)
        self.assertEqual((Path(original["workspace_path"])/"README.md").read_text(),"proposal\n")

    def test_transfer_crash_after_sqlite_commit_recovers_once(self):
        original,job=self.proposal(False);item,args=self.request(job);args["transfer_claims"]=True
        normal=self.broker.scheduler.store.transfer
        def lost(**kwargs):normal(**kwargs);raise RuntimeError("lost transfer response")
        with patch.object(self.broker.scheduler.store,"transfer",side_effect=lost):
            with self.assertRaisesRegex(RuntimeError,"lost transfer"):self.call("build_work",args)
        epoch=self.broker.scheduler.store.get(original["key"])["epoch"]
        self.assertEqual(self.call("build_work",args)["status"],"imported")
        self.assertEqual(self.broker.scheduler.store.get(original["key"])["epoch"],epoch)

    def test_transfer_conflict_does_not_move_claims(self):
        original,job=self.proposal(False)
        self.runner.blob=fixtures.context(extra={"v3/README.md":"conflict\n"})
        item,args=self.request(job);args["transfer_claims"]=True
        before=self.broker.scheduler.store.get(original["key"])
        with self.assertRaisesRegex(ValueError,"source conflict"):self.call("build_work",args)
        self.assertEqual(before,self.broker.scheduler.store.get(original["key"]))
        self.assertFalse(self.broker.scheduler.store.get(item["key"])["scopes"])

    def test_transfer_rejects_unrelated_scopes_and_stale_retry(self):
        original,job=self.proposal(False);item,args=self.request(job);args["transfer_claims"]=True
        store=self.broker.scheduler.store;value=store.get(original["key"])
        store.acquire(value["id"],value["owner"],value["revision"],value["epoch"],[*value["scopes"],"path:docs/extra.md"],"extra-successor-scope")
        with self.assertRaisesRegex(ValueError,"Yield unrelated"):self.call("build_work",args)

    def test_transferred_apply_response_loss_and_source_resumption_are_fenced(self):
        original,job=self.proposal(False);item,args=self.request(job);args["transfer_claims"]=True
        normal=self.broker.handle
        def blocked(request):
            if request.get("name")=="v3_source_apply":raise RuntimeError("lost before apply")
            return normal(request)
        with patch.object(self.broker,"handle",side_effect=blocked):
            with self.assertRaisesRegex(RuntimeError,"lost before apply"):self.call("build_work",args)
        self.assertFalse(self.broker.scheduler.store.get(original["key"])["scopes"])
        job["effects_started"]=True
        with self.assertRaisesRegex(ValueError,"source resumed"):self.call("build_work",args)
        job["effects_started"]=False
        result=self.call("build_work",args);value=self.broker.scheduler.store.get(item["key"])
        self.assertEqual(result["status"],"imported")
        self.assertEqual(self.call("build_work",args),result)
        self.assertEqual(value,self.broker.scheduler.store.get(item["key"]))

    def test_original_claims_must_be_yielded(self):
        original,job=self.proposal(False);item,args=self.request(job)
        with self.assertRaisesRegex(ValueError,"Yield original"):self.call("build_work",args)

    def test_uncertain_effects_and_changed_frozen_source_rejected(self):
        original,job=self.proposal();item,args=self.request(job)
        job["effects_started"]=True
        with self.assertRaisesRegex(ValueError,"Reconcile effects"):self.call("build_work",args)
        job["effects_started"]=False
        (Path(original["workspace_path"])/"README.md").write_text("tampered\n")
        with self.assertRaisesRegex(ValueError,"Frozen proposal changed"):self.call("build_work",args)

    def test_dirty_or_stale_destination_rejected(self):
        original,job=self.proposal();item,args=self.request(job)
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/later.md":"late\n"})
        with self.assertRaisesRegex(ValueError,"baseline is stale"):self.call("build_work",args)
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n"})
        self.write(item,"README.md","unrelated draft\n")
        with self.assertRaisesRegex(ValueError,"Unchanged empty"):self.call("build_work",args)

    def test_interrupted_receipt_completion_does_not_apply_twice(self):
        original,job=self.proposal();item,args=self.request(job)
        save=self.broker.scheduler.write_record
        def fail_once(path,record):
            if record.get("state")=="done":raise RuntimeError("lost reply")
            return save(path,record)
        with patch.object(self.broker.scheduler,"write_record",side_effect=fail_once):
            with self.assertRaisesRegex(RuntimeError,"lost reply"):self.call("build_work",args)
        value=self.broker.scheduler.store.get(item["key"])
        result=self.call("build_work",args)
        self.assertEqual(result["status"],"imported")
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["generation"],value["generation"])

    def test_unauthorized_or_missing_source_rejected(self):
        original,job=self.proposal();item,args=self.request(job)
        with self.assertRaises(PermissionError):self.call("build_work",{**args,"source_job_id":str(uuid.uuid4())})
        self.trusted.pop("local_caller")
        with self.assertRaises(PermissionError):self.call("build_work",args)

    def test_proposal_patch_deletion_rename_modes_and_unterminated_text(self):
        before=fixtures.context(extra={"v3/docs/old.md":"old","v3/docs/remove.md":"gone\n"})
        after=fixtures.context(extra={"v3/docs/new.md":"old"})
        patch_text=fixtures.host.release.proposal_patch(before,after,fixtures.host.context_digest)
        self.assertIn("deleted file mode 100644",patch_text)
        self.assertIn("new file mode 100644",patch_text)
        self.assertIn("\\ No newline at end of file",patch_text)
        many=fixtures.context(extra={"v3/docs/f"+str(i)+".md":"x" for i in range(501)})
        with self.assertRaisesRegex(ValueError,"path bound: 501 files, the limit is 500"):fixtures.host.release.proposal_patch(fixtures.context(),many,fixtures.host.context_digest)

    def test_saved_import_rechecks_source_and_target_before_retry(self):
        original,job=self.proposal();item,args=self.request(job)
        normal=self.broker.handle
        def blocked(request):
            if request.get("name")=="v3_source_apply":raise ValueError("fixture wait")
            return normal(request)
        with patch.object(self.broker,"handle",side_effect=blocked):
            with self.assertRaisesRegex(ValueError,"fixture wait"):self.call("build_work",args)
        job["status"]="running"
        with self.assertRaisesRegex(ValueError,"source resumed"):self.call("build_work",args)
        job["status"]="failed"
        self.write(item,"README.md","new draft\n")
        with self.assertRaisesRegex(ValueError,"stale source inputs"):self.call("build_work",args)

    def test_mode_only_and_binary_proposals(self):
        release=fixtures.host.release;validate=fixtures.host.context_digest
        before=release.entries(fixtures.context(extra={"v3/docs/file.md":"same\n"}),validate)
        after=dict(before);after["v3/docs/file.md"]=(0o755,b"same\n")
        text=release.proposal_patch(release.archive(before,validate),release.archive(after,validate),validate)
        self.assertIn("old mode 100644\nnew mode 100755",text)
        after["v3/docs/file.md"]=(0o644,b"binary\0")
        with self.assertRaisesRegex(ValueError,"Binary successor"):
            release.proposal_patch(release.archive(before,validate),release.archive(after,validate),validate)


class ReleaseReconciliationTests(unittest.TestCase):
    """Recover journal-only failures without reissuing an ownership mutation."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    write=_base.write

    def pending_release(self,committed=False):
        import hashlib
        item=self.begin("release-recovery-task");self.write(item,"README.md","draft\n")
        value=self.broker.scheduler.store.get(item["key"])
        owner=self.broker.scheduler.owner(self.trusted,self.workspace)
        original={"action":"release_claims","task_id":item["task_id"],"request_id":"old-release-request", "reason":"fixture yield",
            "scopes":value["scopes"],"expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        path=self.broker.scheduler.journal_path(owner,original["request_id"],"release-"+item["key"])
        journal={"digest":hashlib.sha256(fixtures.host.canonical(original)).hexdigest(),"state":"pending", "task_key":item["key"],"request_id":original["request_id"]}
        self.broker.scheduler.write_record(path,journal)
        if committed:
            token="release-"+hashlib.sha256(fixtures.host.canonical([owner,item["key"],original["request_id"]])).hexdigest()[:56]
            self.broker.scheduler.store.release_scopes(item["key"],owner,value["revision"],value["epoch"],value["scopes"],original["reason"],token)
        now=self.broker.scheduler.store.get(item["key"])
        args={"action":"reconcile_release","task_id":item["task_id"],"original_request_id":original["request_id"],
            "request_id":"settle-release-request","expected_revision":now["revision"],"expected_epoch":now["epoch"]}
        return item,args,path,original

    def test_abort_uncommitted_retains_claims_source_and_allows_fresh_release(self):
        item,args,path,original=self.pending_release()
        before=self.broker.scheduler.store.get(item["key"]);source=Path(item["workspace_path"])/"README.md"
        result=self.call("build_work",args)
        self.assertEqual(result["status"],"aborted_uncommitted");self.assertFalse(result["scope_mutation_performed"])
        self.assertEqual(before,self.broker.scheduler.store.get(item["key"]))
        self.assertEqual(source.read_text(),"draft\n");self.assertIsNone(self.broker.scheduler.pending(item["key"]))
        self.assertEqual(self.call("build_work",args),result)
        with self.assertRaisesRegex(ValueError,"explicitly reconciled"):self.call("build_work",original)
        fresh={**original,"request_id":"fresh-release-request"}
        self.assertFalse(self.call("build_work",fresh)["scopes"])

    def test_settle_committed_preserves_newer_claims(self):
        item,args,path,original=self.pending_release(True)
        store=self.broker.scheduler.store;value=store.get(item["key"])
        result=store.acquire(value["id"],value["owner"],value["revision"],value["epoch"],["module:asset:docs/other.md","path:docs/other.md"],"new-fixture-claims")
        value=result["task"];item["ownership_inputs_sha256"]="new-input-binding"
        args.update(expected_revision=value["revision"],expected_epoch=value["epoch"])
        settled=self.call("build_work",args)
        self.assertEqual(settled["status"],"settled_committed")
        self.assertEqual(store.get(item["key"]),value)
        self.assertEqual(item["ownership_inputs_sha256"],"new-input-binding")
        self.assertEqual(self.call("build_work",original),settled["release_receipt"])

    def test_retry_after_journal_settlement_does_not_release_again(self):
        item,args,path,original=self.pending_release(True);write=self.broker.scheduler.write_record
        def fail(p,value):
            if p!=path and value.get("state")=="done":raise RuntimeError("lost completion")
            return write(p,value)
        with patch.object(self.broker.scheduler,"write_record",side_effect=fail):
            with self.assertRaisesRegex(RuntimeError,"lost completion"):self.call("build_work",args)
        before=self.broker.scheduler.store.get(item["key"])
        self.assertEqual(self.call("build_work",args)["status"],"settled_committed")
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),before)
        self.assertIsNone(self.broker.scheduler.pending(item["key"]))

    def test_stale_cas_wrong_request_and_changed_retry_rejected(self):
        item,args,path,original=self.pending_release()
        with self.assertRaisesRegex(ValueError,"Stale recovery"):
            self.call("build_work",{**args,"expected_revision":args["expected_revision"]-1})
        with self.assertRaises(FileNotFoundError):self.call("build_work",{**args,"original_request_id":"unknown-release-request"})
        self.call("build_work",args)
        with self.assertRaisesRegex(ValueError,"reused"):self.call("build_work",{**args,"expected_epoch":args["expected_epoch"]+1})

    def test_symlink_and_nonoperator_rejected(self):
        item,args,path,original=self.pending_release();other=path.with_suffix(".original");path.rename(other);path.symlink_to(other)
        with self.assertRaises(OSError):self.call("build_work",args)
        self.trusted.pop("local_caller")
        with self.assertRaises(PermissionError):self.call("build_work",args)

    def test_recovery_never_cancels_active_execution(self):
        item,args,path,original=self.pending_release()
        self.broker.jobs["fixture-active"]={"ownership_id":item["key"],"status":"running","created_at":time.time(),"operation":"build_deploy","job_id":"fixture-active"}
        result=self.call("build_work",args)
        self.assertEqual(result["status"],"aborted_uncommitted")
        self.assertEqual(self.broker.jobs["fixture-active"]["status"],"running")
        self.assertTrue(self.broker.scheduler.store.get(item["key"])["scopes"])

    def test_interrupted_abort_fences_original_retry_until_reconciled(self):
        item,args,path,original=self.pending_release();write=self.broker.scheduler.write_record
        def fail(p,value):
            if p==path and value.get("state")=="rejected":raise RuntimeError("interrupted settlement")
            return write(p,value)
        with patch.object(self.broker.scheduler,"write_record",side_effect=fail):
            with self.assertRaisesRegex(RuntimeError,"interrupted settlement"):self.call("build_work",args)
        before=self.broker.scheduler.store.get(item["key"])
        with self.assertRaisesRegex(ValueError,"reconciliation in progress"):self.call("build_work",original)
        self.assertEqual(self.call("build_work",args)["status"],"aborted_uncommitted")
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),before)
        self.assertIsNone(self.broker.scheduler.pending(item["key"]))


class FeatureProfileBrokerTests(unittest.TestCase):
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    def request(self):
        item=self.begin("feature-profile-fixture");tree=Path(item["workspace_path"]).parent
        return item,{"action":"check","task_id":item["task_id"],"check":"check","expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)),"timeout_seconds":30,"request_id":"feature-check-request"}
    def test_profiles_bind_receipts_and_default_signature_remains_compatible(self):
        import hashlib
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            default=self.call("build_work",args)
            job=self.broker.jobs[default["job_id"]]
            signature=[item["task_id"],"check",args["expected_inputs_sha256"],30]
            self.assertEqual(job["check_signature"],hashlib.sha256(fixtures.host.canonical(signature)).hexdigest())
            self.assertEqual(default["feature_profile"],"default")
            with self.assertRaisesRegex(ValueError,"different inputs"):self.call("build_work",{**args,"feature_profile":"live"})
            live=self.call("build_work",{**args,"request_id":"live-check-request","feature_profile":"live"})
            self.assertEqual(live["feature_profile"],"live");self.assertNotEqual(live["job_id"],default["job_id"])
            self.assertNotEqual(self.broker.jobs[live["job_id"]]["check_signature"],job["check_signature"])
            call=self.broker.check_runs[live["job_id"]]
            with patch.object(self.runner.executor,"check",return_value="live compiler result"):
                self.broker._execute_check(*call)
            receipt=self.call("build_work",{**args,"request_id":"live-check-request","feature_profile":"live"})
            self.assertEqual(receipt["feature_profile"],"live");self.assertEqual(receipt["status"],"completed")
            self.assertEqual(self.broker._view(self.broker.jobs[live["job_id"]])["feature_profile"],"live")
        self.assertFalse(self.runner.calls)
        self.assertEqual(item["status"],"open");self.assertNotIn("job_id",item)
    def test_a_check_whose_container_never_started_is_queued_again_once(self):
        """#527 (job 722ab49b): Docker too slow to create the build container is not the change's fault. The check
        is queued again once; a second time it fails, so a broken Docker cannot loop."""
        item,args=self.request();self.broker.resources.enabled=True
        executor_module=fixtures.host.executor_module
        with patch.object(self.broker,"_start_next"):
            queued=self.call("build_work",args)
            job=self.broker.jobs[queued["job_id"]]
            call=self.broker.check_runs[queued["job_id"]]
            not_started=executor_module.ContainerNotStarted("starting the build container failed after 3 tries (last: create timed out)")
            with patch.object(self.runner.executor,"check",side_effect=not_started), \
                    patch.object(self.broker,"_remove_job_containers",return_value=True):
                self.broker._execute_check(*call)
            self.assertEqual(("queued","queued_check"),(job["status"],job["phase"]))
            self.assertIn("did not start",job["reason"]);self.assertTrue(job["container_requeued"])
            self.assertNotIn("preemptions",job)
            job.update(status="running",phase="checking_source")
            with patch.object(self.runner.executor,"check",side_effect=not_started), \
                    patch.object(self.broker,"_remove_job_containers",return_value=True):
                self.broker._execute_check(*call)
            self.assertEqual("failed",job["status"])

    def test_a_check_the_server_had_no_room_for_is_queued_again_then_ends_as_not_run(self):
        """#567 (job e1f52811): 45 minutes in line, nothing compiled, reported as a failed check."""
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            queued=self.call("build_work",args)
            job=self.broker.jobs[queued["job_id"]]
            call=self.broker.check_runs[queued["job_id"]]
            no_room=self.broker.resources.AdmissionTimeout("Resource admission timed out: headroom")
            for attempt in range(1,fixtures.host.ADMISSION_REQUEUES+1):
                with patch.object(self.runner.executor,"check",side_effect=no_room), \
                        patch.object(self.broker,"_remove_job_containers",return_value=True):
                    self.broker._execute_check(*call)
                self.assertEqual(("queued",attempt),(job["status"],job["admission_requeues"]))
                self.assertIn("queued again",job["reason"]);self.assertNotIn("failure_kind",job);self.assertNotIn("preemptions",job)
                job.update(status="running",phase="checking_source")
            with patch.object(self.runner.executor,"check",side_effect=no_room), \
                    patch.object(self.broker,"_remove_job_containers",return_value=True):
                self.broker._execute_check(*call)
        self.assertEqual("cancelled",job["status"]);self.assertIn("Not run",job["reason"]);self.assertNotIn("failure_kind",job)

    def test_no_room_never_hides_a_part_that_failed(self):
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            queued=self.call("build_work",args)
            job=self.broker.jobs[queued["job_id"]]
            job["check_parts_result"]=[{"part":"test:storage","status":"failed"},{"part":"test:other","status":"pending"}]
            with patch.object(self.runner.executor,"check",side_effect=self.broker.resources.AdmissionTimeout("Resource admission timed out: headroom")):
                self.broker._execute_check(*self.broker.check_runs[queued["job_id"]])
        self.assertEqual("failed",job["status"]);self.assertNotIn("admission_requeues",job)

    def test_a_check_preempted_for_a_release_is_queued_again_not_ended(self):
        # README "Release priority": a release waiting for memory stops a running check, which is queued again.
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            queued=self.call("build_work",args)
            job=self.broker.jobs[queued["job_id"]]
            call=self.broker.check_runs[queued["job_id"]]
            release={"job_id":"r"*8+"-0000-4000-8000-"+"0"*12,"task_id":"urgent-release"}
            trigger={"rule":"pressure_controller","cause":"memory_pressure","available_bytes":22*1024**3,
                     "reserve_bytes":5*1024**3,"psi_some_avg10":7.5,"psi_threshold_percent":5,"psi_seconds":5.2,"sampled_at":time.time()-6}
            def compile_then_stop(*_args,**_kwargs):
                self.broker._preempt_checks([job["job_id"]],release,trigger)
                self.assertTrue(self.broker.job_cancellations[job["job_id"]].is_set())
                raise PermissionError("host job stop requested; reconcile any interrupted effects")
            with patch.object(self.runner.executor,"check",side_effect=compile_then_stop), \
                    patch.object(self.broker,"_remove_job_containers",return_value=True), \
                    patch.object(self.broker.scheduler.board,"call") as board, \
                    patch.object(fixtures.host,"broker_log") as logged:
                self.broker._execute_check(*call)
        self.assertEqual(("queued","queued_check"),(job["status"],job["phase"]))
        self.assertNotIn("preempt_requeue",job)
        self.assertEqual(release["job_id"],job["preemptions"][-1]["by"])
        # 12-21 9d24ed16: every stop says why, on the receipt and in broker-error.log.
        self.assertEqual(trigger,job["preemptions"][-1]["trigger"])
        line=next(c.args[0] for c in logged.call_args_list if "pre-empted" in c.args[0])
        for part in ("pressure_controller","memory_pressure","available 22.0 GiB","reserve 5.0 GiB","some avg10 7.5% (threshold 5%) for 5.2s","sampled 6."):
            self.assertIn(part,line)
        self.assertNotIn(job["job_id"],self.broker.job_cancellations)   # a fresh stop event when it runs again
        posted=[c.args[0] for c in board.call_args_list if c.args and c.args[0].get("action")=="post"]
        self.assertEqual([item["task_id"]],[p["to_task"] for p in posted]);self.assertIn("queued", posted[0]["text"])
        # A pressure stop whose fresh reading shows memory recovered is dropped: the check keeps running.
        job.update(status="running",phase="checking_source")
        with patch.object(fixtures.host,"broker_log") as logged:
            self.broker._preempt_checks([job["job_id"]],release,trigger,lambda:None)
        self.assertNotIn("preempt_requeue",job)
        self.assertIn("dropped: memory no longer low",logged.call_args.args[0])
        fresh={**trigger,"available_bytes":3*1024**3,"cause":"available_below_reserve","rechecked":True}
        self.broker._preempt_checks([job["job_id"]],release,trigger,lambda:dict(fresh))
        self.assertEqual({**fresh,"decided":trigger},job["preempt_requeue"]["trigger"])
        job.pop("preempt_requeue");job.update(status="queued",phase="queued_check")
        # Only a running check is stopped: the queued one is left alone.
        self.broker._preempt_checks([job["job_id"]],release)
        self.assertNotIn("preempt_requeue",job)
    def test_a_check_stopped_for_an_undo_says_so_and_waits_for_no_release(self):
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            queued=self.call("build_work",args);job=self.broker.jobs[queued["job_id"]]
            def undo(*_args,**_kwargs):
                with patch.object(self.broker,"_maintenance",return_value={"drained":True,"task_id":"broker-auto-revert"}):self.broker._install_frees_checks()
                raise PermissionError("host job stop requested")
            with patch.object(self.runner.executor,"check",side_effect=undo),patch.object(self.broker,"_remove_job_containers",return_value=True):
                self.broker._execute_check(*self.broker.check_runs[queued["job_id"]])
        self.assertEqual(("queued","stopped for the undo of a broker install; queued again"),(job["status"],job["reason"]))
        self.assertIsNone(self.broker._stopped_check_held(job))
        self.assertEqual(["a broker install","release abcdefgh"],[fixtures.host.set_aside_for(by)for by in("install","abcdefghij")])
    def test_a_check_stopped_for_a_release_waits_until_that_release_switches(self):
        """#422: started again at once, the same release stopped it at its next phase (12-24: 12:41:41 and 12:50:16)."""
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):queued=self.call("build_work",args)
        job=self.broker.jobs[queued["job_id"]];rid="r"*8+"-0000-4000-8000-"+"0"*12
        job["preemptions"]=[{"by":"earlier"},{"by":rid}]
        self.assertEqual({job["job_id"]},self.broker.resources.stopped_checks(rid))
        self.assertEqual(set(),self.broker.resources.stopped_checks("earlier"))
        self.assertIsNone(self.broker._check_held(job))   # that release is not known (any more)
        release=self.broker.jobs[rid]={"job_id":rid,"task_id":"urgent","operation":"build_deploy","status":"running","created_at":1.}
        for change in ({},{"active_phases":[{"phase":"package"}]},{"phase_timings":[{"phase":"image_build_api"}]},{"publication_wait":{"state":"admitted"}}):
            with self.subTest(**change):
                release.update(change);self.assertIn("stopped for release rrrrrrrr (task urgent)",self.broker._check_held(job))
        with patch.object(self.broker.pool,"submit")as submit:
            self.broker._start_next();submit.assert_not_called()
            self.assertIn("stopped for release",job["waiting_reason"])
            for change in ({"status":"failed"},{"status":"needs_decision"},{"status":"queued"},{"status":"parked"},{"effects_started":True},
                           {"publication_wait":{"state":"waiting"}}):
                with self.subTest(**change),patch.dict(release,change):self.assertIsNone(self.broker._check_held(job))
            release["status"]="completed";self.broker._start_next();submit.assert_called_once()
        self.assertEqual("running",job["status"]);self.assertNotIn("waiting_reason",job)
    def test_a_broker_install_drain_holds_new_checks_until_resume(self):
        # 12-22: a check started during an install's drain pushed the install back; it now waits for resume.
        item,args=self.request();self.broker.resources.enabled=True
        self.call("build_service_maintenance",{"action":"drain","task_id":"other-maintenance-task"})
        with patch.object(self.broker.pool,"submit")as submit:
            result=self.call("build_work",args)
            job=self.broker.jobs[result["job_id"]]
            self.assertEqual(job["status"],"queued");submit.assert_not_called()
            self.assertIn("held by the broker install of task other-maintenance-task",job["waiting_reason"])
            self.call("build_service_maintenance",{"action":"resume","task_id":"other-maintenance-task"})
            self.assertEqual(job["status"],"running");submit.assert_called_once()
    def test_the_same_passed_check_is_answered_from_its_result_and_a_failed_one_runs_with_a_hint(self):
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker.pool,"submit"):
            first=self.broker.jobs[self.call("build_work",args)["job_id"]]
            result={"task_id":item["task_id"],"job_id":first["job_id"],"status":"completed"}
            def end(job,status):
                self.broker.active_jobs.discard(job["job_id"])
                job.update(status=status,finished_at=time.time(),check_result={**result,"job_id":job["job_id"],"status":status})
            end(first,"completed")
            again=self.call("build_work",{**args,"request_id":"second-request"})
            self.assertEqual((again["job_id"],again["reused"]),(first["job_id"],True))
            self.assertNotIn("not kept",again["note"])
            # Finish arguments sent with it are not kept, and the reply says so.
            with patch.object(fixtures.host,"audit_check",return_value=True):
                told=self.call("build_work",{**args,"request_id":"with-intent","intent":"what the user asked for"})
            self.assertIn("intent sent with it were not kept: send them with finish",told["note"])
            # Off, it runs again; a failed check always does, and says so.
            with patch.dict(fixtures.host.CONFIG["scheduler"],{"check_reactions":{"reuse_passed":False}}):
                third=self.call("build_work",{**args,"request_id":"third-request"})
            self.assertNotEqual(third["job_id"],first["job_id"]);self.assertNotIn("reused",third)
            # A result of only the affected tests answers while that setting is on, not once it is off.
            end(self.broker.jobs[third["job_id"]],"completed")
            self.broker.jobs[third["job_id"]]["affected_tests"]={"scope":"affected"}
            self.assertTrue(self.call("build_work",{**args,"request_id":"affected-on"})["reused"])
            with patch.dict(fixtures.host.CONFIG["scheduler"],{"check_reactions":{"affected_tests":False}}):
                whole=self.call("build_work",{**args,"request_id":"affected-off"})
            self.assertNotIn("reused",whole);end(self.broker.jobs[whole["job_id"]],"cancelled")
            end(self.broker.jobs[third["job_id"]],"failed")
            fourth=self.call("build_work",{**args,"request_id":"fourth-request"})
            self.assertEqual(self.broker.jobs[fourth["job_id"]]["status"],"running")
            self.assertIn(fixtures.host.SAME_CHECK_HINT,fourth["note"])
    def test_speed_hints_name_broad_filters_missing_compiles_and_wide_changes(self):
        host=fixtures.host;on={"hints":True,"split_areas":3};item={"task_id":"hint-task"}
        hints=lambda task,selected=None,parts=None,changed=(),settings=on:self.broker._check_hints(item,task,selected,parts,changed,False,settings)
        self.assertEqual(hints("test","tests::"),[host.BROAD_FILTER_HINT])
        self.assertEqual(hints("combined",None,["compile:live","test:route,test"]),[host.BROAD_FILTER_HINT])
        self.assertEqual(hints("test","route::tests"),[])
        rust=["v3/crates/modules/billing/src/a.rs"]
        self.assertEqual(hints("crate",changed=rust),[])
        self.assertEqual(hints("test","billing",changed=rust),[host.COMPILE_FIRST_HINT])
        self.assertEqual(hints("test","billing",changed=rust),[])  # once per task
        # A hint cut by the limit of two was not shown: the next check brings it.
        item={"task_id":"hint-task-2"};three=rust+["v3/crates/modules/files/src/b.rs","v3/web/admin/pages/x.js"]
        self.assertEqual(hints("test","tests::",changed=three),[host.BROAD_FILTER_HINT,host.COMPILE_FIRST_HINT])
        self.assertEqual(hints("test","billing",changed=three),[host.SPLIT_CHANGE_HINT]);item={"task_id":"hint-task"}
        wide=rust+["v3/crates/modules/files/src/b.rs","v3/web/admin/pages/x.js","v3/docs/a.md","v3/tests/test_a.py"]
        self.assertEqual(len(host.change_areas(wide)),3)
        self.assertEqual(hints("test","tests::",changed=wide,settings={**on,"hints":False}),[])
        self.assertEqual(hints("ui_test",changed=wide),[host.SPLIT_CHANGE_HINT])
        for text in (host.SAME_CHECK_HINT,host.BROAD_FILTER_HINT,host.COMPILE_FIRST_HINT,host.SPLIT_CHANGE_HINT):self.assertLessEqual(len(text),240)
    def test_a_pause_holds_a_check_and_a_release_until_it_ends(self):
        item,args=self.request();self.broker.resources.enabled=True
        act=lambda action,**more:self.call("build_service_maintenance",{"action":action,**more})
        act("pause",minutes=30)
        release=self.broker.jobs["r"*8]={"job_id":"r"*8,"task_id":"page","operation":"ui_deploy","status":"queued","isolated":True,
                                         "created_at":1.,"user_id":"codex-local","workspace":"w"}
        with patch.object(self.broker.pool,"submit")as submit,patch.object(self.broker,"_save"):
            job=self.broker.jobs[self.call("build_work",args)["job_id"]]
            submit.assert_not_called()
            for held in (job,release):
                self.assertEqual(held["status"],"queued");self.assertIn("the queue is paused until",held["waiting_reason"])
            del self.broker.jobs["r"*8]
            act("unpause");self.assertEqual(job["status"],"running");submit.assert_called_once()
    def test_an_uncertain_release_holds_releases_but_checks_still_start(self):
        # 12-18: uncertain release 63689b49 left six jobs from six sessions queued with none running.
        item,args=self.request();self.broker.resources.enabled=True
        self.broker.jobs["held-release"]={"job_id":"held-release","operation":"build_deploy","status":"queued","isolated":True,"created_at":time.time()}
        hold={"job_id":"uncertain","operation":"build_deploy"}
        with patch.object(self.broker,"_show_queue_hold",return_value=hold),patch.object(self.broker,"_lease")as lease,\
             patch.object(self.broker.pool,"submit")as submit:
            result=self.call("build_work",args)
            self.assertEqual(self.broker.jobs[result["job_id"]]["status"],"running");submit.assert_called_once()
            lease.assert_not_called()
        self.assertEqual(self.broker.jobs["held-release"]["status"],"queued")
    def test_invalid_profiles_never_create_jobs(self):
        item,args=self.request();self.broker.resources.enabled=True
        for value in ["arbitrary","--features all",[],{},True]:
            with self.assertRaisesRegex(ValueError,"Unsupported"):self.call("build_work",{**args,"feature_profile":value})
        with self.assertRaisesRegex(ValueError,"only to compile"):self.call("build_work",{**args,"check":"test","feature_profile":"live"})
        self.assertFalse(self.broker.jobs)
    def test_live_requires_normal_resource_admission(self):
        item,args=self.request();self.broker.resources.enabled=False
        with self.assertRaisesRegex(PermissionError,"resource admission"):self.call("build_work",{**args,"feature_profile":"live"})

    def test_in_app_filtered_tests_follow_resource_admission(self):
        import hashlib
        item,args=self.request();self.trusted.pop("local_caller");self.trusted["lease_until"]=time.time()+30
        test={**args,"check":"test","test_filter":"startup_requeues_restart_cancelled"}
        self.broker.resources.enabled=False
        with self.assertRaisesRegex(PermissionError,"resource admission"):self.call("build_work",test)
        self.broker.resources.enabled=True
        with self.assertRaisesRegex(ValueError,"only to check=test"):self.call("build_work",{**args,"test_filter":"startup_requeues_restart_cancelled"})
        with self.assertRaisesRegex(PermissionError,"compiler cap"):self.call("build_work",{**test,"compiler_memory_cap":4026531840})
        self.assertFalse(self.broker.jobs)
        with patch.object(self.broker,"_start_next"):result=self.call("build_work",test)
        job=self.broker.jobs[result["job_id"]];self.assertEqual(job["test_filter"],"startup_requeues_restart_cancelled")
        signature=[item["task_id"],"test",args["expected_inputs_sha256"],30,"startup_requeues_restart_cancelled"]
        self.assertEqual(job["check_signature"],hashlib.sha256(fixtures.host.canonical(signature)).hexdigest())

    def test_a_check_that_names_a_missing_test_is_refused_before_it_is_queued(self):
        item=self.begin("missing-names");tree=Path(item["workspace_path"]);self.broker.resources.enabled=True
        (tree/"src").mkdir(exist_ok=True);(tree/"src/named.rs").write_text("fn keeps_order() {}\nmade!(by_macro);\n")
        (tree/"tests").mkdir(exist_ok=True);(tree/"tests/test_real.py").write_text("")
        args={"action":"check","task_id":item["task_id"],"timeout_seconds":30,"request_id":"missing-name-request",
              "expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree.parent))}
        for named,what in(({"check":"test","test_filter":"keeps_order,keeps_ordre"},"test keeps_ordre \\(nearest: keeps_order\\)"),
                          ({"check":"combined","parts":["compile:default","test:keeps_ordre"]},"test keeps_ordre"),
                          ({"check":"ui_test","ui_tests":["web/none.test.mjs"]},"file web/none.test.mjs"),
                          ({"check":"python_test","python_tests":["tests/test_rael.py"]},"file tests/test_rael.py \\(nearest: test_real\\)")):
            with self.subTest(named),self.assertRaisesRegex(ValueError,"Not in this task's source: "+what):self.call("build_work",{**args,**named})
        self.assertFalse(self.broker.jobs)
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{**args,"check":"test","test_filter":"by_macro"})
            self.assertIn("test by_macro",result["note"])
            with patch.object(fixtures.host.executor_module,"missing_tests",side_effect=OSError("gone")):
                self.assertIn("job_id",self.call("build_work",{**args,"request_id":"lookup-fault-request","check":"test","test_filter":"keeps_ordre"}))

    def test_fmt_and_clippy_bind_the_task_changed_rust_files(self):
        item=self.begin("lint-paths-fixture");tree=Path(item["workspace_path"]).parent
        (Path(item["workspace_path"])/"src").mkdir(exist_ok=True);(Path(item["workspace_path"])/"src/lint_fixture.rs").write_text("fn f() {}\n")
        (Path(item["workspace_path"])/"README.md").write_text("changed, not Rust\n")
        args={"action":"check","task_id":item["task_id"],"check":"fmt","expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)),"timeout_seconds":30,"request_id":"lint-check-request"}
        self.broker.resources.enabled=False
        with self.assertRaisesRegex(PermissionError,"resource admission"):self.call("build_work",args)
        self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            job=self.broker.jobs[self.call("build_work",args)["job_id"]]
            clippy=self.broker.jobs[self.call("build_work",{**args,"check":"clippy","request_id":"clippy-check-request"})["job_id"]]
        self.assertEqual(job["lint_paths"],["src/lint_fixture.rs"]);self.assertEqual(clippy["check_task"],"clippy")
        with self.assertRaisesRegex(ValueError,"only to compile"):self.call("build_work",{**args,"request_id":"lint-live","feature_profile":"live"})

    def test_ui_test_check_runs_selected_fixtures_without_publication(self):
        item=self.begin("ui-test-check-fixture");tree=Path(item["workspace_path"]).parent
        (Path(item["workspace_path"])/"ui").mkdir(exist_ok=True);(Path(item["workspace_path"])/"ui/fixture.js").write_text("export const value=1;\n")
        args={"action":"check","task_id":item["task_id"],"check":"ui_test","expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)),"timeout_seconds":30,"request_id":"ui-check-request"}
        self.broker.resources.enabled=True
        with self.assertRaisesRegex(ValueError,"only to compile"):self.call("build_work",{**args,"feature_profile":"live"})
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",args)
            job=self.broker.jobs[result["job_id"]];self.assertEqual(job["changed_paths"],["v3/ui/fixture.js"])
            passed={"executed_tests":["v3/ui/fixture.browser.test.mjs"],"reused_tests":[]}
            with patch.object(self.broker.ui_publication,"prewarm",return_value=passed)as prewarm:
                receipt=self.broker._execute_check(*self.broker.check_runs[result["job_id"]])
            self.assertIs(prewarm.call_args.args[0],job)
            self.assertEqual(receipt["status"],"completed");self.assertIn("fixture.browser.test.mjs",receipt["log_excerpt"])
            failing=self.call("build_work",{**args,"request_id":"ui-check-failing"})
            with patch.object(self.broker.ui_publication,"prewarm",side_effect=RuntimeError("pageerror: Cannot read properties of null")):
                receipt=self.broker._execute_check(*self.broker.check_runs[failing["job_id"]])
        self.assertEqual(receipt["status"],"failed");self.assertIn("pageerror: Cannot read properties of null",receipt["log_excerpt"])
        self.assertFalse(self.runner.calls);self.assertEqual(item["status"],"open")
    def test_a_gate_check_without_a_test_to_run_completes_as_not_applicable(self):
        """#813: it was recorded as failed, and finish then reported a failed check on these inputs."""
        item=self.begin("gate-none");tree=Path(item["workspace_path"]).parent
        (Path(item["workspace_path"])/"README.md").write_text("words\n")
        args={"action":"check","task_id":item["task_id"],"check":"python_test","python_tests":["gate"],"request_id":"gate-none-request",
              "expected_inputs_sha256":self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree)),"timeout_seconds":30}
        with patch.object(self.broker,"_start_next"),patch.object(self.broker,"python_test_check")as ran:
            job=self.broker.jobs[self.call("build_work",args)["job_id"]]
            with patch.object(fixtures.host,"broker_gate_tests",return_value=[]):
                receipt=self.broker._execute_check(*self.broker.check_runs[job["job_id"]])
        ran.assert_not_called()
        self.assertEqual((receipt["status"],job["python_test_result"]["status"],job["python_test_result"]["ran"]),("completed","not_applicable",0))
        self.assertIn("none ran",job["reason"]);self.assertNotIn("failure_kind",job)
        self.assertIn("broker_tests",[row["phase"]for row in job["phase_history"]])
    def test_ui_waivers_accept_the_app_request_id_and_name_bad_fields(self):
        item=self.begin("ui-waiver-request-id")
        test="web/shell/shell.browser.test.mjs::phone edge swipes switch between the main page and the chat, kept in the address"
        row={"test":test,"reason":"known swipe fixture timeout, unrelated CSS"}
        page=Path(item["workspace_path"])/test.split("::")[0];page.parent.mkdir(parents=True,exist_ok=True);page.write_text("test('"+test.split("::")[1]+"', () => {});\n")
        with self.assertRaisesRegex(ValueError,"Not in this task's source: test web/shell/shell.browser.test.mjs::phone swipes"):
            self.call("build_work",{"action":"ui_waivers","task_id":item["task_id"],"ui_waivers":[{**row,"test":test.split("::")[0]+"::phone swipes"}]})
        result=self.call("build_work",{"action":"ui_waivers","task_id":item["task_id"],"request_id":"app-retry-1","ui_waivers":[row]})
        self.assertEqual([(w["test"],w["name"])for w in result["ui_waivers"]],[("v3/web/shell/shell.browser.test.mjs",test.split("::")[1])])
        coded=page.with_name("coded.test.mjs");coded.write_text("test('the website\\u2019s card', () => {});\n")
        waived=self.call("build_work",{"action":"ui_waivers","task_id":item["task_id"],"ui_waivers":[{**row,"test":"web/shell/coded.test.mjs::the website’s card"}]})
        self.assertEqual(waived["ui_waivers"][0]["name"],"the website’s card")
        with self.assertRaisesRegex(ValueError,"unexpected: broker_extra"):
            self.call("build_work",{"action":"ui_waivers","task_id":item["task_id"],"broker_extra":1,"ui_waivers":[row]})
        self.assertEqual(self.call("build_work",{"action":"ui_waivers","task_id":item["task_id"],"ui_waivers":[]})["ui_waivers"],[])
    def test_check_start_and_finish_refusal_name_the_rule(self):
        item,args=self.request()
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",args)
        self.assertIn("makes its result stale",result["note"])
        with self.assertRaisesRegex(ValueError,"finish takes task_id and expected_inputs_sha256.*the begin summary is the release note"):
            self.call("build_work",{"action":"finish","task_id":item["task_id"],"expected_inputs_sha256":"0"*64,"summary":"x"})
    def test_a_queued_check_lost_in_a_restart_is_rebuilt_or_cancelled_with_a_reason(self):
        item,args=self.request()
        with patch.object(self.broker,"_start_next"):
            first=self.broker.jobs[self.call("build_work",args)["job_id"]]
        self.assertEqual(first["check_timeout"],30)
        # A restart empties check_runs; the old shutdown also revoked the job without a reason.
        self.broker.check_runs.clear();first.update(revoked=True,lease_until=time.time()-1)
        self.assertTrue(self.broker._restore_queued_check(first))
        call=self.broker.check_runs[first["job_id"]]
        self.assertIs(call[0],first);self.assertEqual((call[4],call[5],call[6]),(args["expected_inputs_sha256"],"check",30))
        self.assertFalse(first["revoked"]);self.assertGreater(first["lease_until"],time.time());self.assertEqual(first["status"],"queued")
        self.broker.check_runs.clear()
        revoked={**first,"revoke_reason":"revoked: build permission changed"}
        self.assertFalse(self.broker._restore_queued_check(revoked))
        self.assertEqual(revoked["status"],"cancelled");self.assertIn("build permission changed",revoked["reason"])
        (Path(item["workspace_path"])/"README.md").write_text("changed after queueing\n")
        # It runs on the draft as it is now, unless it carries a release (README "A waiting check uses the newest draft").
        newer=dict(first);self.assertTrue(self.broker._restore_queued_check(newer));self.assertNotEqual(args["expected_inputs_sha256"],newer["inputs_sha256"])
        self.assertEqual(newer["inputs_sha256"],self.broker.check_runs.pop(first["job_id"])[4])
        changed=dict(first);item["then_release"]={"check":first["job_id"]}
        self.assertFalse(self.broker._restore_queued_check(changed))
        self.assertEqual(changed["status"],"cancelled");self.assertIn("task changed since",changed["reason"]);self.assertIn("finished_at",changed)
        item["status"]="closed";closed=dict(first)
        self.assertFalse(self.broker._restore_queued_check(closed))
        self.assertIn("no longer open",closed["reason"]);self.assertNotIn(first["job_id"],self.broker.check_runs)
    def test_a_check_queued_past_its_run_window_still_runs_and_a_revoked_one_is_refused(self):
        # 12-20: check 9ac5b654 waited 16 min in the queue and was cancelled unrun ("authorization
        # expired"): its lease was its run window (timeout + 120 s), counted from queueing.
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            job=self.broker.jobs[self.call("build_work",args)["job_id"]]
            self.assertGreater(job["lease_until"],time.time()+fixtures.host.QUEUED_CHECK_SECONDS-60)
            # 15 minutes pass in the queue: far beyond the 30 s timeout + 120 s.
            job["created_at"]-=900;job["lease_until"]-=900
            with patch.object(self.runner.executor,"check",return_value="compiler passed")as check:
                receipt=self.broker._execute_check(*self.broker.check_runs[job["job_id"]])
            self.assertEqual(receipt["status"],"completed");check.assert_called_once()
            # The run window starts at the start: the lease narrowed to timeout + 120 s from then.
            self.assertLessEqual(job["lease_until"],time.time()+30+120)
            revoked=self.broker.jobs[self.call("build_work",{**args,"request_id":"revoked-check-request"})["job_id"]]
            revoked.update(revoked=True,revoke_reason="revoked: build permission changed")
            with patch.object(self.runner.executor,"check",return_value="must not run")as check:
                receipt=self.broker._execute_check(*self.broker.check_runs[revoked["job_id"]])
            check.assert_not_called()
            self.assertEqual(revoked["status"],"cancelled");self.assertIn("build permission changed",revoked["reason"])
            # An app session's check keeps the short lease its session renews; only local and bridge callers queue for hours.
            self.trusted.pop("local_caller");self.trusted["lease_until"]=time.time()+30
            app=self.broker.jobs[self.call("build_work",{**args,"request_id":"app-check-request"})["job_id"]]
            self.assertLessEqual(app["lease_until"],time.time()+30+120)
    def test_a_set_aside_check_stays_queued_across_a_restart(self):
        # 12-21: check de3684e9 had started, was preempted by releases and queued again; an install's restart
        # ended it as interrupted. It is queued again like a running check; a cancel request still ends it,
        # and a release that started and was queued again is unchanged (interrupted).
        import copy,uuid
        item,args=self.request()
        with patch.object(self.broker,"_start_next"):
            job=self.broker.jobs[self.call("build_work",args)["job_id"]]
        started={"status":"queued","phase":"queued_check","started_at":time.time()-60,"preemptions":[{"at":time.time()-30}],"phase_history":[{"phase":"compile_test","at":time.time()-50}]}
        cancelled=copy.deepcopy(job);cancelled.update(started,job_id=str(uuid.uuid4()),cancel_request=True)
        release=copy.deepcopy(job);release.update(started,job_id=str(uuid.uuid4()),operation="build_deploy",phase="queued")
        release.pop("isolated",None);job.update(started)
        for row in (job,cancelled,release):self.broker.jobs[row["job_id"]]=row;self.broker._save(row)
        def run(argv,**kw):
            return fixtures.host.subprocess.CompletedProcess(argv,0,stdout="",stderr="")
        self.broker.shutdown()
        with patch.object(fixtures.host.subprocess,"run",run),patch.object(fixtures.host.Broker,"_start_next"):
            self.broker=fixtures.host.Broker(self.root/"jobs",self.runner)
        jobs=self.broker.jobs
        self.assertEqual((jobs[job["job_id"]]["status"],jobs[job["job_id"]]["reason"]),("queued","broker restarted; check queued again"))
        self.assertEqual(jobs[cancelled["job_id"]]["status"],"cancelled")
        self.assertEqual(jobs[release["job_id"]]["status"],"interrupted")
    def test_a_check_a_broker_stop_interrupts_is_queued_again_after_the_restart(self):
        # 12-20: a broker install's restart cancelled checks 778724ee, 174a9868 and 699d794e: the stop's
        # PermissionError overwrote the running state request_shutdown leaves for the restart to requeue.
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            job=self.broker.jobs[self.call("build_work",args)["job_id"]]
        call=self.broker.check_runs[job["job_id"]]
        (self.root/"jobs"/"checks"/job["job_id"]/"source").mkdir(parents=True)  # what the interrupted run extracted
        # Revoked, expired and cancel-requested checks still end cancelled; the plain one runs last and stays.
        for change,expected in (({"revoked":True,"revoke_reason":"revoked: build permission changed"},"cancelled"),
                                ({"lease_until":0},"cancelled"),({"cancel_request":True},"cancelled"),({},"running")):
            job.update(status="queued",revoked=False,lease_until=time.time()+600)
            for key in("cancel_request","revoke_reason","shutdown_requeue","check_result"):job.pop(key,None)
            def stop(*arguments,change=change):
                self.broker.request_shutdown();job.update(change)
                raise PermissionError("host job stop requested; reconcile any interrupted effects")
            with patch.object(self.runner.executor,"check",side_effect=stop),patch.object(self.broker,"_start_next"):
                self.broker._execute_check(*call)
            self.assertEqual(job["status"],expected,change)
        self.assertNotIn("check_result",job);self.assertIn("queued again",job["reason"])
        # The restarted broker removes its containers, queues it again and rebuilds it from the unchanged draft.
        def run(argv,**kw):
            return fixtures.host.subprocess.CompletedProcess(argv,0,stdout="c1\n" if argv[:2]==["docker","ps"] else "",stderr="")
        self.broker.shutdown()
        with patch.object(fixtures.host.subprocess,"run",run),patch.object(fixtures.host.Broker,"_start_next"):
            self.broker=fixtures.host.Broker(self.root/"jobs",self.runner)
        self.broker.scheduler.mode="enforce"
        restarted=self.broker.jobs[job["job_id"]]
        self.assertEqual((restarted["status"],restarted["reason"]),("queued","broker restarted; check queued again"))
        self.assertTrue(self.broker._restore_queued_check(restarted));self.assertIn(job["job_id"],self.broker.check_runs)
        # Its first run's scratch is gone, so the second run's source extract does not find it (12-20: d1ef4296, 60eb293b).
        self.assertFalse((self.root/"jobs"/"checks"/job["job_id"]).exists())
    def test_live_input_race_is_stale_without_publication(self):
        item,args=self.request();self.broker.resources.enabled=True
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{**args,"feature_profile":"live"})
            invocation=self.broker.check_runs[result["job_id"]]
            def mutate(*arguments):
                (Path(item["workspace_path"])/"README.md").write_text("changed while checking\n")
                return "compiler passed"
            with patch.object(self.runner.executor,"check",side_effect=mutate):
                receipt=self.broker._execute_check(*invocation)
        self.assertEqual(receipt["status"],"stale");self.assertEqual(receipt["feature_profile"],"live")
        self.assertNotEqual(receipt["inputs_sha256"],args["expected_inputs_sha256"])
        self.assertFalse(self.runner.calls);self.assertEqual(item["status"],"open")
    def test_unified_forwarding_preserves_profile_and_request_identity(self):
        item,args=self.request()
        with patch.object(self.broker,"cargo_request",return_value={"status":"queued"})as call:
            self.broker.unified_build({"trusted":self.trusted,"workspace":self.workspace},{**args,"feature_profile":"live"})
        self.assertEqual(call.call_args.args[0]["feature_profile"],"live")
        self.assertEqual(call.call_args.args[0]["request_id"],args["request_id"])

class SubmissionRecoveryTests(unittest.TestCase):
    """Unchanged source can submit after yielding claims without receipt rewrites."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    write=_base.write

    def proposal(self):
        item=self.begin("unchanged-submit-fixture")
        self.write(item,"README.md","retained maintenance proposal\n")
        blob=self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent)
        return item,self.broker.scheduler_digest(blob)

    def submit(self,item,digest):
        self.broker.scheduler.submit(item,self.trusted,self.workspace,["v3/README.md"],digest)
        return self.broker.scheduler.store.get(item["key"])

    def release(self,item):
        value=self.broker.scheduler.store.get(item["key"])
        return self.call("build_work",{"action":"release_claims","task_id":item["task_id"],
            "scopes":value["scopes"],"reason":"Yield unpublished maintenance claims",
            "request_id":"submit-yield-"+str(value["revision"]),
            "expected_revision":value["revision"],"expected_epoch":value["epoch"]})

    def test_legacy_receipt_survives_release_and_unchanged_resubmission(self):
        import hashlib
        item,digest=self.proposal();scheduler=self.broker.scheduler;store=scheduler.store
        value=store.get(item["key"])
        legacy="submit-"+hashlib.sha256((item["key"]+digest).encode()).hexdigest()[:48]
        original=store.edited(value["id"],value["owner"],value["revision"],value["epoch"],legacy)
        item["ownership_inputs_sha256"]=digest;item["source_generation"]=original["generation"]
        self.broker._save_work();self.release(item)
        self.assertNotIn("ownership_inputs_sha256",item)
        result=self.submit(item,digest)
        self.assertEqual(result["generation"],original["generation"]+1)
        self.assertEqual(store.receipt(legacy),original)
        self.assertEqual(self.submit(item,digest)["generation"],result["generation"])
        current=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(Path(item["workspace_path"]).parent))
        self.assertEqual(current,digest)
        self.assertFalse(self.broker.jobs)

    def test_committed_submission_recovers_lost_work_save_after_restart(self):
        item,digest=self.proposal();saved=dict(item)
        with patch.object(self.broker,"_save_work",side_effect=OSError("fixture lost work save")):
            with self.assertRaises(OSError):self.submit(item,digest)
        store=self.broker.scheduler.store
        committed=store.get(item["key"])
        item.clear();item.update(saved)
        self.broker.scheduler.store=type(store)(store.path)
        recovered=self.submit(item,digest)
        self.assertEqual(recovered["generation"],committed["generation"])
        self.assertEqual(recovered["revision"],committed["revision"])
        self.assertEqual(item["source_generation"],committed["generation"])
        self.assertEqual(item["ownership_inputs_sha256"],digest)

    def test_stale_work_marker_cannot_reuse_released_epoch(self):
        item,digest=self.proposal();first=self.submit(item,digest)
        self.release(item);item["ownership_inputs_sha256"]=digest
        second=self.submit(item,digest)
        self.assertGreater(second["epoch"],first["epoch"])
        self.assertEqual(second["generation"],first["generation"]+1)
        self.assertEqual(second["evidence"]["submission"]["epoch"],second["epoch"])


class RuntimeReadabilityTests(unittest.TestCase):
    """Validate proposed mount isolation and identities before a candidate can affect runtime."""
    def setUp(self):
        import copy
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup);self.root=Path(self.temp.name)
        self.assets=self.root/"assets";self.assets.mkdir();self.identity=str(uuid.uuid4());self.publication=self.assets/"releases"/self.identity
        (self.publication/"v3/abilities").mkdir(parents=True);(self.publication/"v3/config").mkdir();(self.assets/"artifacts").mkdir()
        self.config={**fixtures.host.CONFIG,"state_root":str(self.root/"jobs")}
        self.previous={role:{"Id":role+"-before","Image":"sha256:"+("1"if role=="api"else"2")*64,
            "HostConfig":{"Mounts":[{"Type":"bind","Source":str(self.root/"private-data"),"Target":"/state","ReadOnly":False},
                {"Type":"bind","Source":str(self.root/"live"),"Target":"/code","ReadOnly":False},
                {"Type":"bind","Source":str(self.root/"socket"),"Target":"/run/control.sock","ReadOnly":True},
                {"Type":"bind","Source":str(self.root/"old"),"Target":"/live-v3","ReadOnly":True},
                {"Type":"bind","Source":str(self.root/"old"),"Target":"/opt/v3/plugins/abilities","ReadOnly":True}]}}for role in ("api","loop")}
        self.job={"job_id":self.identity,"inputs_sha256":"a"*64,"images":{role:value["Image"]for role,value in self.previous.items()}}
        self.calls=[]
        def command(argv,timeout):
            self.calls.append(argv)
            return json.dumps({"files":10,"runtime_files":1}if "python3"in argv else{"catalog_version":"fixture"})
        self.runner=types.SimpleNamespace(command=command,inspect=lambda name:self.previous["api"if name==fixtures.host.TARGETS[0]else"loop"],current_asset_id=lambda:self.identity)
    def run_preflight(self,publication_id=None):
        with patch.object(fixtures.host,"CONFIG",self.config),patch.object(fixtures.host,"ASSET_ROOT",self.assets),                patch.object(fixtures.host.release,"verify_publication",return_value={"candidate_sha256":"a"*64}),                patch.object(fixtures.host.subprocess,"run"):
            return fixtures.host.Runner.preflight_runtime_mounts(self.runner,self.job,self.previous,publication_id)
    def test_checks_both_application_images_and_worker_with_source_only_mounts(self):
        proof=self.run_preflight()
        # Four runtime checks, then (since 2cb434b3, by design) the boot launcher hash probe for a release's own image.
        self.assertEqual(len(self.calls),5);self.assertEqual(proof["status"],"passed")
        # The four run at once, so they are told apart by what they run, not by their order.
        self.assertIn("sha256sum",self.calls[4]);self.assertEqual(self.calls[4][self.calls[4].index("--user")+1],"65534:65534")
        self.assertEqual([(c["role"],c["identity"])for c in proof["checks"]],[("api","application"),("api","worker_catalog"),("api","worker"),("loop","application")])
        for argv in self.calls:
            self.assertEqual(argv[argv.index("--network")+1],"none");self.assertIn("--read-only",argv)
            self.assertNotIn("/state"," ".join(argv));self.assertNotIn("control.sock"," ".join(argv))
            for i,arg in enumerate(argv):
                if arg=="--mount":self.assertTrue(argv[i+1].endswith(",readonly"))
        users=[argv[argv.index("--user")+1]for argv in self.calls[:4]if "--validate-assets=/opt/v3/assets/current/v3"in argv]
        app,worker=(str(self.config[name+"_uid"])+":"+str(self.config[name+"_gid"])for name in ("app","worker"))
        self.assertEqual(sorted(users),sorted([app,worker,app]))
    def test_the_four_checks_run_at_once_with_the_jobs_context(self):
        import threading
        together=threading.Barrier(4);seen=[];plain=self.runner.command
        self.runner.job_context=threading.local();self.runner.job_context.job=self.job
        def command(argv,timeout):
            if "sha256sum"not in argv:together.wait(10);seen.append(getattr(self.runner.job_context,"job",None)is self.job)
            return plain(argv,timeout)
        self.runner.command=command
        self.assertEqual(self.run_preflight()["status"],"passed");self.assertEqual(seen,[True]*4)
    def test_one_failed_check_fails_the_step_after_all_ended(self):
        import time
        ended=[]
        def command(argv,timeout):
            if "python3"in argv:raise RuntimeError("worker cannot read")
            time.sleep(0.2);ended.append(1);return json.dumps({"catalog_version":"fixture"})
        self.runner.command=command
        with self.assertRaisesRegex(RuntimeError,"worker cannot read"):self.run_preflight()
        self.assertEqual(len(ended),3);self.assertNotIn("runtime_preflight",self.job)
    def test_worker_probe_checks_baked_bytes_and_compiles_the_script(self):
        import subprocess
        self.run_preflight();argv=next(c for c in self.calls if "python3"in c);program=argv[argv.index("-c")+1]
        self.assertIn("/opt/v3",program);self.assertIn("Baked runtime Python source differs",program)
        self.assertIn("compile(body",program);self.assertIn("runtime_files",program)
        self.assertEqual(argv[argv.index("--user")+1],str(self.config["worker_uid"])+":"+str(self.config["worker_gid"]))
        baked=self.root/"baked";baked.mkdir()
        for name in ("sandbox.py",):
            (baked/name).write_text("pass\n");(self.publication/"v3"/name).write_text("pass\n")
        program=program.replace('pathlib.Path("/opt/v3")','pathlib.Path('+repr(str(baked))+')')
        result=subprocess.run(["python3","-I","-B","-c",program,str(self.publication)],capture_output=True,text=True)
        self.assertEqual(result.returncode,0,result.stderr);self.assertEqual(json.loads(result.stdout)["runtime_files"],1)
        (baked/"sandbox.py").write_text("changed=True\n")
        result=subprocess.run(["python3","-I","-B","-c",program,str(self.publication)],capture_output=True,text=True)
        self.assertNotEqual(result.returncode,0);self.assertIn("differs from frozen",result.stderr)
    def test_incomplete_baked_probe_does_not_certify_readability(self):
        self.runner.command=lambda argv,timeout:json.dumps({"files":10}if "python3"in argv else{"catalog_version":"fixture"})
        with self.assertRaisesRegex(ValueError,"incomplete"):self.run_preflight()
        self.assertNotIn("runtime_preflight",self.job)

    def test_failure_does_not_record_success_or_change_current_pointer(self):
        def rejected(argv,timeout):raise RuntimeError("candidate unreadable")
        self.runner.command=rejected
        with self.assertRaisesRegex(RuntimeError,"candidate unreadable"):self.run_preflight()
        self.assertNotIn("runtime_preflight",self.job);self.assertFalse((self.assets/"current").exists())
    def test_changed_runtime_and_pointer_are_fenced(self):
        before=self.runner.inspect
        self.runner.inspect=lambda name:{**before(name),"Id":"newer-runtime"}
        with self.assertRaisesRegex(ValueError,"Runtime changed"):self.run_preflight()
        self.runner.inspect=before;self.runner.current_asset_id=lambda:str(uuid.uuid4())
        with self.assertRaisesRegex(ValueError,"source changed"):self.run_preflight(self.identity)
    def test_private_view_symlink_is_rejected(self):
        view=Path(self.config["state_root"])/self.identity/"runtime-preflight-view";view.parent.mkdir(parents=True);view.symlink_to(self.root)
        with self.assertRaisesRegex(ValueError,"view symlink"):self.run_preflight()
    def test_semantically_invalid_catalog_cannot_pass(self):
        self.runner.command=lambda argv,timeout:"{}"
        with self.assertRaisesRegex(ValueError,"catalog validator"):self.run_preflight()

    def test_actual_worker_probe_rejects_malformed_configuration(self):
        import subprocess,sys
        self.run_preflight();argv=next(c for c in self.calls if "python3"in c);program=argv[argv.index("-c")+1]
        source=self.root/"worker-fixture";(source/"v3/config").mkdir(parents=True);(source/"v3/config/example.json").write_text("{}")
        baked=self.root/"configuration-runtime";baked.mkdir()
        for name in ("sandbox.py",):
            (baked/name).write_text("pass\n");(source/"v3"/name).write_text("pass\n")
        program=program.replace('pathlib.Path("/opt/v3")','pathlib.Path('+repr(str(baked))+')')
        passed=subprocess.run([sys.executable,"-c",program,str(source)],capture_output=True,timeout=5)
        self.assertEqual(passed.returncode,0)
        (source/"v3/config/example.json").write_text("malformed-json")
        failed=subprocess.run([sys.executable,"-c",program,str(source)],capture_output=True,timeout=5)
        self.assertNotEqual(failed.returncode,0)

    def test_restrictive_broker_umask_does_not_hide_public_probe_directories(self):
        import os
        previous=os.umask(0o077)
        try:
            self.run_preflight()
            view=Path(self.config["state_root"])/self.identity/"runtime-preflight-view"
            for folder in (view,view/"releases",view/"releases"/self.identity,view/"artifacts"):
                self.assertEqual(folder.stat().st_mode&0o777,0o755)
        finally:os.umask(previous)

class RuntimePrestopGateTests(unittest.TestCase):
    setUp=fixtures.BuildTests.setUp
    tearDown=fixtures.BuildTests.tearDown
    call=fixtures.BuildTests.call
    build=fixtures.BuildTests.build
    wait=fixtures.BuildTests.wait
    deploy=fixtures.BuildTests.deploy
    def test_unreadable_candidate_fails_before_any_consumer_mutation(self):
        import copy
        built=self.wait(self.build());before=copy.deepcopy(self.runner.containers);self.runner.calls.clear()
        def unreadable(job,previous):raise ValueError("runtime mount unreadable")
        self.runner.preflight_runtime_mounts=unreadable
        result=self.wait(self.deploy(built))
        self.assertEqual(result["status"],"failed");self.assertEqual(result["phase"],"checking_runtime_mounts")
        self.assertEqual(self.runner.containers,before)
        self.assertFalse(any(c[0]in {"stop","rename","create","start","activate_assets","promote"}for c in self.runner.calls))
    def test_successful_gate_precedes_first_stop(self):
        built=self.wait(self.build());self.runner.calls.clear()
        self.runner.preflight_runtime_mounts=lambda job,previous:self.runner.calls.append(("runtime_mount_preflight",))
        result=self.wait(self.deploy(built));self.assertEqual(result["status"],"completed")
        gate=next(i for i,c in enumerate(self.runner.calls)if c[0]=="runtime_mount_preflight")
        self.assertTrue(all(gate<i for i,c in enumerate(self.runner.calls)if c[0]=="stop"))

class BrowserSyncTests(unittest.TestCase):
 """The browser container follows the API image and never fails the release."""
 def broker(self,containers,healthy=True):
  host=fixtures.host;broker=object.__new__(host.Broker);broker._save=lambda job:None
  calls=[]
  class Runner:
   secrets=[]
   def inspect_recovery(self,name):return containers.get(name)
   def inspect(self,name):return containers[name]
   def create(self,name,image,previous,release_root=None,as_name=None):
    calls.append(("create",as_name,image));containers[as_name]={"Image":image}
   def stop(self,name):calls.append(("stop",name))
   def rename(self,name,target):calls.append(("rename",name,target));containers[target]=containers.pop(name)
   def start(self,name):calls.append(("start",name))
   def healthy(self,name,image):return healthy
  broker.runner=Runner();return broker,calls
 def test_follows_the_api_image_with_a_rollback_copy(self):
  host=fixtures.host;job={"job_id":str(uuid.uuid4())}
  containers={host.TARGETS[0]:{"Image":"sha256:new"},host.BROWSER:{"Image":"sha256:old"}}
  broker,calls=self.broker(containers);broker._sync_browser(job)
  self.assertEqual(job["browser_sync"]["status"],"completed")
  self.assertEqual(containers[host.BROWSER]["Image"],"sha256:new")
  self.assertEqual(containers[host.BROWSER+"-pre-build-"+job["job_id"]]["Image"],"sha256:old")
 def test_absent_or_current_browser_is_left_alone(self):
  host=fixtures.host;job={"job_id":str(uuid.uuid4())}
  broker,calls=self.broker({host.TARGETS[0]:{"Image":"sha256:new"}});broker._sync_browser(job)
  self.assertEqual(calls,[]);self.assertNotIn("browser_sync",job)
  broker,calls=self.broker({host.TARGETS[0]:{"Image":"sha256:a"},host.BROWSER:{"Image":"sha256:a"}});broker._sync_browser(job)
  self.assertEqual(calls,[]);self.assertEqual(job["browser_sync"]["status"],"current")
 def test_unhealthy_browser_restores_its_predecessor(self):
  host=fixtures.host;job={"job_id":str(uuid.uuid4())}
  containers={host.TARGETS[0]:{"Image":"sha256:new"},host.BROWSER:{"Image":"sha256:old"}}
  broker,calls=self.broker(containers,healthy=False);broker._sync_browser(job)
  self.assertEqual(job["browser_sync"]["status"],"failed");self.assertTrue(job["browser_sync"]["restored"])
  self.assertEqual(containers[host.BROWSER]["Image"],"sha256:old")
  self.assertEqual(containers[host.BROWSER+"-failed-build-"+job["job_id"]]["Image"],"sha256:new")
 def test_a_failed_rename_starts_the_stopped_browser_again(self):
  host=fixtures.host;job={"job_id":str(uuid.uuid4())}
  containers={host.TARGETS[0]:{"Image":"sha256:new"},host.BROWSER:{"Image":"sha256:old"}}
  broker,calls=self.broker(containers);rename=broker.runner.rename
  def taken(name,target):
   if "-pre-build-" in target:raise RuntimeError("name already in use")
   return rename(name,target)
  broker.runner.rename=taken;broker._sync_browser(job)
  self.assertEqual(job["browser_sync"]["status"],"failed");self.assertTrue(job["browser_sync"]["restored"])
  self.assertEqual(calls[-1],("start",host.BROWSER));self.assertEqual(containers[host.BROWSER]["Image"],"sha256:old")
 def test_browser_names_pass_the_recovery_boundary(self):
  from unittest.mock import Mock
  runner=fixtures.host.Runner();runner.command=Mock(return_value="")
  self.assertIsNone(runner.inspect_recovery(fixtures.host.BROWSER))
  self.assertIsNone(runner.inspect_recovery(fixtures.host.BROWSER+"-pre-build-"+str(uuid.uuid4())))

class RecoveryDockerBoundaryTests(unittest.TestCase):
 def test_discovery_distinguishes_absence_errors_and_identity_races(self):
  from unittest.mock import Mock
  runner=fixtures.host.Runner();name=fixtures.host.TARGETS[0]
  runner.command=Mock(return_value="")
  self.assertIsNone(runner.inspect_recovery(name))
  runner.command.side_effect=RuntimeError("Docker unavailable")
  with self.assertRaisesRegex(RuntimeError,"Docker unavailable"):runner.inspect_recovery(name)
  runner.command=Mock(return_value="a"*64+"\n")
  with patch.object(runner,"inspect",return_value={"Id":"b"*64,"Name":"/"+name}):
   with self.assertRaisesRegex(ValueError,"discovery changed"):runner.inspect_recovery(name)
  with self.assertRaisesRegex(ValueError,"outside development"):runner.inspect_recovery("production")

 def test_created_release_containers_have_exact_recovery_labels(self):
  from unittest.mock import Mock
  runner=fixtures.host.Runner();job=str(uuid.uuid4());runner.job_context.job={"job_id":job}
  runner.command=Mock(return_value=json.dumps([{"Config":{}}]))
  connection=Mock();response=connection.getresponse.return_value;response.status=201;response.read.return_value=json.dumps({"Id":"a"*64}).encode()
  previous={"Image":"sha256:"+"1"*64,"Config":{"Env":[],"Labels":{"existing":"preserved"}},"HostConfig":{}}
  with patch.object(fixtures.host,"DockerHTTP",return_value=connection),patch.object(runner,"published_runtime_source",return_value=Path("/published")),patch.object(fixtures.host.release,"release_mounts",return_value={}):
   self.assertEqual(runner.create(fixtures.host.TARGETS[0],"sha256:"+"2"*64,previous,"/frozen"),"a"*64)
  labels=json.loads(connection.request.call_args.kwargs["body"])["Labels"]
  self.assertEqual(labels,{"existing":"preserved","webagent.release.job":job,"webagent.release.role":"api","webagent.release.instance":fixtures.host.CONFIG["instance"]})
 def test_inspect_redacts_only_secret_named_environment_values(self):
  from unittest.mock import Mock
  host=fixtures.host;value="synthetic-"+"credential-"+uuid.uuid4().hex
  env=["V3_PROCESS_ROLE=loop","V3_STATE_ROOT=/state","SOME_API_"+"KEY="+value,"EXTRA_NAMED=listed-value"]
  runner=host.Runner();runner.command=Mock(return_value=json.dumps([{"Config":{"Env":env}}]))
  with patch.dict(host.CONFIG["scheduler"],{"secret_env_names":["EXTRA_NAMED"]}):runner.inspect(host.TARGETS[0])
  text=host.scrub("src/engine/loop/run.rs /state "+value+" listed-value",runner.secrets)
  self.assertEqual(text,"src/engine/loop/run.rs /state [redacted] [redacted]")
  with patch.object(config.pwd,"getpwnam",side_effect=ConfigurationTests().account):
   installed=config.defaults("/srv/one");installed.update(service_account="builder",source_owner="owner")
   self.assertEqual(config.validate(installed)["scheduler"]["secret_env_names"],[])
   for invalid in ("NAME",["BAD NAME"],[1]):
    with self.assertRaises(ValueError):config.validate({**installed,"scheduler":{"secret_env_names":invalid}})
 def test_rejected_create_keeps_a_bounded_scrubbed_docker_reason(self):
  from unittest.mock import Mock
  runner=fixtures.host.Runner();runner.secrets=["inspected-private-value"]
  runner.command=Mock(return_value=json.dumps([{"Config":{}}]))
  private="private-env-value-"+uuid.uuid4().hex
  previous={"Image":"sha256:"+"1"*64,"Config":{"Env":["SETTING="+private]},"HostConfig":{}}
  message="Duplicate mount point: /code; "+private+" inspected-private-value "+"x"*900
  connection=Mock();response=connection.getresponse.return_value;response.status=400;response.read.return_value=json.dumps({"message":message}).encode()
  with patch.object(fixtures.host,"DockerHTTP",return_value=connection):
   with self.assertRaises(RuntimeError)as caught:runner.create(fixtures.host.TARGETS[1],"sha256:"+"2"*64,previous)
  reason=str(caught.exception)
  self.assertTrue(reason.startswith("development container create failed (400): Duplicate mount point: /code"))
  self.assertNotIn(private,reason);self.assertNotIn("inspected-private-value",reason);self.assertLess(len(reason),400)
  # Non-JSON bodies are bounded too, and a duplicate target is refused before Docker is asked.
  response.read.return_value=b"<html>"+private.encode()+b"</html>"
  with patch.object(fixtures.host,"DockerHTTP",return_value=connection):
   with self.assertRaises(RuntimeError)as caught:runner.create(fixtures.host.TARGETS[1],"sha256:"+"2"*64,previous)
  self.assertNotIn(private,str(caught.exception))
  duplicate={**previous,"HostConfig":{"Mounts":[{"Type":"bind","Source":"/a","Target":"/code"},{"Type":"bind","Source":"/b","Target":"/code/"}]}}
  connection.reset_mock()
  with patch.object(fixtures.host,"DockerHTTP",return_value=connection):
   with self.assertRaisesRegex(ValueError,"duplicate /code"):runner.create(fixtures.host.TARGETS[0],"sha256:"+"2"*64,duplicate)
  connection.request.assert_not_called()

 def test_consecutive_releases_inherit_stable_mounts_and_settings(self):
  """Each release inherits the previous container; a later one must not drift (job 204bdea6)."""
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory()as folder:
   root=Path(folder);checkout=root/"checkout";assets=root/"assets";data=root/"data"
   for path in ("plugins","workspaces","runtime","gate-runtime"):(checkout/path).mkdir(parents=True)
   data.mkdir();assets.mkdir()
   def published(job):
    target=assets/"releases"/job
    for path in ("v3/config","v3/abilities"):(target/path).mkdir(parents=True,exist_ok=True)
    return target
   bind=lambda source,target,ro=False:{"Type":"bind","Source":str(source),"Target":target,"ReadOnly":ro}
   first=published(str(uuid.uuid4()))
   common=[bind(first/"v3/config","/opt/v3/config",True),bind(checkout/"workspaces","/workspaces"),bind(checkout/"runtime","/run/v3"),
           bind(assets,"/opt/v3/assets",True),bind(data,"/state")]
   tmpfs={"/run":"rw,nosuid,nodev,size=16m","/tmp":"rw,nosuid,nodev,size=32m"}
   # The deployed shapes before the /code and /runtime rename: the API's writable checkout;
   # the loop's read-only checkout plus nested plugins. Releases move them to the new targets.
   containers={"api":{"Mounts":[*common,bind(first/"v3","/live-v3",True),bind(checkout,"/live-checkout")],"Tmpfs":tmpfs,"PidsLimit":10},
               "loop":{"Mounts":[*common,bind(checkout/"gate-runtime","/run/v3/gate"),bind(first/"v3/plugins/abilities","/opt/v3/plugins/abilities",True),
                                 bind(checkout,"/live-checkout",True),bind(checkout/"plugins","/live-checkout/plugins",True)],"Tmpfs":tmpfs,"Memory":5}}
   image={"Env":["PATH=/usr/bin"],"Cmd":["v3"],"Labels":{}}
   previous={role:{"Image":"sha256:"+"1"*64,"Config":{**image,"Env":["PATH=/usr/bin","SETTING=kept"]},"HostConfig":host}
             for role,host in containers.items()}
   runner=fixtures.host.Runner();runner.command=Mock(return_value=json.dumps([{"Config":image}]))
   # The launcher layout, whatever the host's external-worker switch says.
   runner.worker_external_ready=Mock(return_value=False)
   generations=[]
   layout={"checkout_root":str(checkout),"app_state_root":str(data),"workspace_root":str(checkout/"workspaces"),
           "runtime_root":str(checkout/"runtime/build")}
   with patch.object(fixtures.host,"SOURCE",checkout),patch.object(fixtures.host,"ASSET_ROOT",assets),patch.dict(fixtures.host.CONFIG,layout):
    for _ in range(3):
     job=str(uuid.uuid4());runner.job_context.job={"job_id":job}
     with patch.object(runner,"published_runtime_source",return_value=published(job)):
      configs={role:runner.container_config(name,"sha256:"+"2"*64,previous[role],"/frozen")for role,name in zip(("api","loop"),fixtures.host.TARGETS)}
     generations.append((job,configs))
     previous={role:{"Image":config["Image"],"Config":{k:v for k,v in config.items()if k!="HostConfig"},"HostConfig":config["HostConfig"]}
               for role,config in configs.items()}
   def shape(job,config):
    # Only the release directory may change between generations.
    mounts=sorted((m["Target"],m["Source"].replace(job,"JOB"),bool(m.get("ReadOnly")))for m in config["HostConfig"]["Mounts"])
    host={k:v for k,v in config["HostConfig"].items()if k!="Mounts"}
    labels={k:v for k,v in config["Labels"].items()if k!="webagent.release.job"}
    return mounts,host,sorted(config["Env"]),labels,config.get("Cmd")
   for role in ("api","loop"):
    shapes=[shape(job,configs[role])for job,configs in generations]
    self.assertEqual(shapes[1],shapes[2],role)
    targets=[m[0]for m in shapes[2][0]]
    self.assertEqual(len(targets),len(set(targets)),role)
    self.assertIn("SETTING=kept",shapes[2][2])
    # The frozen release has no ui/ folder here; the web root is still set explicitly, once.
    self.assertEqual(1,shapes[2][2].count("V3_WEB_ROOT=/opt/v3/assets/current/v3/web"),role)
    self.assertEqual(1,shapes[2][2].count("V3_UI_ROOT=/opt/v3/assets/current/v3/ui"),role)
   job,configs=generations[2]
   loop={m[0]:m[1:]for m in shape(job,configs["loop"])[0]}
   self.assertEqual(loop["/code"],(str(checkout),True));self.assertEqual(loop["/code/plugins"],(str(checkout/"plugins"),True))
   api={m[0]:m[1:]for m in shape(job,configs["api"])[0]}
   self.assertEqual(api["/code"],(str(checkout),False))
   self.assertEqual(loop["/runtime/gate"],(str(checkout/"gate-runtime"),False));self.assertEqual(api["/runtime"][0],str(checkout/"runtime"))
   for mounts in (loop,api):
    self.assertFalse({"/live-checkout","/live-checkout/plugins","/run/v3","/run/v3/gate"}&set(mounts))
   # The in-container launcher (not external) keeps its identity-switching capabilities, CAP_KILL included.
   self.assertEqual(sorted(fixtures.host.LAUNCHER_CAPS),configs["api"]["HostConfig"]["CapAdd"])
   self.assertNotIn("CapAdd",configs["loop"]["HostConfig"])
   # Stream D1: the loop joins the worker's group (webagent-work) to reach the tool socket, once,
   # across generations; the API gets it from its launcher instead.
   self.assertEqual([str(fixtures.host.WORK_GID)],configs["loop"]["HostConfig"]["GroupAdd"])
   self.assertFalse(configs["api"]["HostConfig"].get("GroupAdd"))

class AutomaticBrokerIdentityTests(unittest.TestCase):
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call

    def begin_new(self,label,request=None,**kwargs):
        return self.call("build_work",{"action":"begin","broker_id":"new","label":label,"summary":"Fixture "+label,
            "request_id":request or label+"-begin",**kwargs})

    def digest(self,begun):
        tree=Path(begun["workspace_path"]).parent
        return self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))

    def write_new(self,path="docs/first.md",request="automatic-first-write",**kwargs):
        begun=self.begin_new(request)
        return self.call("file_write",{"path":path,"content":"first\n","broker_id":begun["broker_id"],"request_id":request,
            "expected_inputs_sha256":self.digest(begun),**kwargs})

    def test_new_default_switch_and_returned_identity(self):
        first=self.write_new();bid=first["broker_id"]
        self.assertEqual(bid,"automatic-first-write")
        second=self.write_new("docs/second.md","automatic-second-write")
        self.assertNotEqual(bid,second["broker_id"])
        current=self.call("file_read",{"path":"docs/second.md"})
        self.assertEqual(current["broker_id"],second["broker_id"])
        switched=self.call("file_read",{"path":"docs/first.md","broker_id":bid})
        self.assertEqual(switched["broker_id"],bid)
        self.assertEqual(self.call("file_read",{"path":"docs/first.md"})["broker_id"],bid)

    def test_retry_new_after_restart_never_creates_twice(self):
        args={"action":"begin","broker_id":"new","label":"restart-retry","summary":"Restart retry","request_id":"automatic-first-begin"}
        first=self.call("build_work",args);count=len(self.broker.work)
        state=self.broker.state;self.broker.shutdown();self.broker=fixtures.host.Broker(state,self.runner)
        self.assertEqual(self.call("build_work",args)["broker_id"],first["broker_id"]);self.assertEqual(len(self.broker.work),count)
        with self.assertRaisesRegex(ValueError,"reused"):self.call("build_work",{**args,"summary":"different"})

    def test_new_labelled_begin_takes_purpose_and_retries_with_a_newer_one(self):
        for broker_id,label in ((None,"purpose-plain"),("new","purpose-new")):
            args={"action":"begin","label":label,"summary":"S","request_id":"automatic-"+label,"purpose":"the user's words"}
            if broker_id:args={**args,"broker_id":broker_id,"paths":["docs/x.md"]}
            first=self.call("build_work",args)
            item=next(i for i in self.broker.work.values() if i["task_id"]==label)
            self.assertEqual(item["purpose"],"the user's words")
            # The app rereads the newest chat message on a retry, so a changed purpose keeps the request ID.
            self.assertEqual(self.call("build_work",{**args,"purpose":"a newer message"})["broker_id"],first["broker_id"])
            self.assertEqual(item["purpose"],"a newer message")
            state=self.broker.state;self.broker.shutdown();self.broker=fixtures.host.Broker(state,self.runner)

    def test_new_work_needs_a_free_label_and_a_summary(self):
        count=len(self.broker.work)
        with self.assertRaisesRegex(ValueError,"start with action=begin"):self.call("file_write",{"path":"README.md","content":"x\n","broker_id":"new","request_id":"automatic-unlabelled-write"})
        with self.assertRaisesRegex(ValueError,"requires label"):self.call("build_work",{"action":"begin","broker_id":"new","summary":"No label","request_id":"automatic-no-label"})
        with self.assertRaisesRegex(ValueError,"requires label"):self.begin_new("Bad_Label","automatic-bad-label")
        with self.assertRaisesRegex(ValueError,"requires summary"):self.call("build_work",{"action":"begin","broker_id":"new","label":"no-summary","request_id":"automatic-no-summary"})
        self.assertEqual(len(self.broker.work),count)
        self.begin_new("taken-label","automatic-taken-first")
        with self.assertRaisesRegex(ValueError,"already used"):self.begin_new("taken-label","automatic-taken-second")

    def test_begin_with_other_work_selected_names_broker_id_new(self):
        self.begin_new("selected-work","automatic-selected-first")
        count=len(self.broker.work)
        with self.assertRaisesRegex(ValueError,'begin with broker_id "new"'):
            self.call("build_work",{"action":"begin","label":"other-work","summary":"Other work","request_id":"automatic-selected-other"})
        self.assertEqual(len(self.broker.work),count)

    def test_branch_defaults_do_not_redirect_other_branches(self):
        self.trusted["broker_scope"]="branch-one";first=self.write_new()
        self.trusted["broker_scope"]="branch-two";second=self.write_new("docs/second.md","automatic-second-write")
        self.trusted["broker_scope"]="branch-one"
        self.assertEqual(self.call("file_read",{"path":"docs/first.md"})["broker_id"],first["broker_id"])
        self.trusted["broker_scope"]="branch-two"
        self.assertEqual(self.call("file_read",{"path":"docs/second.md"})["broker_id"],second["broker_id"])

    def test_trusted_provenance_requires_no_model_session_id(self):
        self.trusted.pop("local_caller",None);self.trusted["lease_until"]=time.time()+30
        self.trusted["session_name"]="  Abilities   chart\nfix  ";first=self.write_new()
        self.assertEqual(first["broker_context"]["provenance"],{"origin":"webagent","session_id":self.workspace,"session_name":"Abilities chart fix"})
        key=next(k for k,item in self.broker.work.items()if item["task_id"]==first["broker_id"])
        self.assertEqual(self.broker.scheduler.session(key),"Abilities chart fix")
        with self.assertRaises(ValueError):self.write_new("docs/spoof.md","automatic-spoof-write",session_id=str(uuid.uuid4()))

    def test_explicit_unknown_closed_and_mixed_aliases_do_not_create(self):
        count=len(self.broker.work)
        with self.assertRaisesRegex(ValueError,"Unknown Broker ID"):self.call("file_read",{"path":"README.md","broker_id":"unknown-broker"})
        self.assertEqual(len(self.broker.work),count)
        first=self.write_new();bid=first["broker_id"]
        item=next(item for item in self.broker.work.values()if item["task_id"]==bid);item["status"]="closed";self.broker._save_work()
        with self.assertRaisesRegex(ValueError,"no longer open"):self.call("file_read",{"path":"README.md","broker_id":bid})
        with self.assertRaisesRegex(ValueError,"not both"):self.call("file_read",{"path":"README.md","broker_id":bid,"task_id":bid})
        with self.assertRaisesRegex(ValueError,"never a release"):self.call("build_work",{"action":"finish","broker_id":"new","request_id":"automatic-bad-finish"})

    def test_a_note_without_broker_id_comes_from_the_current_work(self):
        self._base.board(self);begun=self.begin_new("note-author","automatic-note-begin")
        posted=self.call("build_work",{"action":"note","reason":"Waiting on docs/index.md","request_id":"automatic-note-post"})
        self.assertEqual(posted["status"],"posted");self.assertEqual(posted["broker_id"],begun["broker_id"])

    def test_a_refused_call_that_changed_nothing_keeps_its_request_id_usable(self):
        begun=self.begin_new("ticket-refused","automatic-ticket-begin")
        args={"path":"docs/ticket.md","content":"x\n","broker_id":begun["broker_id"],"request_id":"automatic-ticket-write"}
        with self.assertRaises(ValueError):self.call("file_write",{**args,"expected_inputs_sha256":"0"*64})
        written=self.call("file_write",{**args,"expected_inputs_sha256":self.digest(begun)})
        self.assertEqual(written["broker_id"],begun["broker_id"])
        # A call that took effect keeps its request ID spent.
        with self.assertRaisesRegex(ValueError,"reused"):self.call("file_write",{**args,"content":"y\n","expected_inputs_sha256":self.digest(begun)})

    def test_existing_work_keeps_digest_and_ownership_gates(self):
        first=self.write_new();bid=first["broker_id"]
        args={"path":"docs/first.md","content":"changed\n","broker_id":bid,"request_id":"automatic-second-edit"}
        with self.assertRaisesRegex(ValueError,"needs expected_inputs_sha256"):self.call("file_write",args)
        with self.assertRaisesRegex(ValueError,"stale task inputs"):self.call("file_write",{**args,"expected_inputs_sha256":"0"*64,"request_id":"automatic-stale-edit"})
        self.assertEqual(self.call("file_write",{**args,"request_id":"automatic-valid-edit","expected_inputs_sha256":first["workspace_inputs_sha256"]})["status"],"success")

    def test_anchored_draft_writes_need_no_digest(self):
        # #149: writes anchored to the current bytes were refused until the agent fetched the task digest.
        bid=self.write_new()["broker_id"]
        def write(name,request,**args):return self.call(name,{"broker_id":bid,"request_id":request,**args})["status"]
        self.assertEqual(write("file_edit","automatic-anchored-edit",path="docs/first.md",old_text="first",new_text="edited"),"success")
        self.assertEqual(write("file_write","automatic-anchored-append",path="docs/first.md",content="more\n",mode="append"),"success")
        self.assertEqual(write("file_write","automatic-anchored-create",path="docs/second.md",content="x\n",mode="create"),"success")
        self.assertEqual(write("file_write","automatic-anchored-new",path="docs/third.md",content="x\n"),"success")
        # A line-number edit, a whole-file replace and a delete of an existing file still need the digest.
        with self.assertRaisesRegex(ValueError,"needs expected_inputs_sha256"):write("file_edit","automatic-line-edit",path="docs/first.md",start_line=1,end_line=1,new_text="x\n")
        with self.assertRaisesRegex(ValueError,"needs expected_inputs_sha256"):write("file_write","automatic-replace",path="docs/second.md",content="y\n")
        with self.assertRaisesRegex(ValueError,"needs expected_inputs_sha256"):write("file_write","automatic-delete",path="docs/third.md",delete=True)

    def test_another_chats_broker_id_names_the_owner_and_the_read(self):
        # #94: agents passed another chat's label as broker_id and got a bare "Unknown Broker ID".
        self.trusted["session_name"]="Owner chat";bid=self.write_new()["broker_id"]
        self.workspace=str(uuid.uuid4());self.trusted={**self.trusted,"session_id":self.workspace,"session_name":"Reader chat"}
        status=self.call("build_work",{"action":"status","broker_id":bid})
        self.assertEqual((status["own"],status["other"][0]["task_id"],status["other"][0]["read_only"]),([],bid,True))
        with self.assertRaisesRegex(ValueError,r"^Unknown Broker ID in this caller session: .*another chat's task \(session \"Owner chat\".*status task_id .*take_over task_id")as other:
            self.call("build_work",{"action":"review","broker_id":bid})
        with self.assertRaisesRegex(ValueError,"no broker task is named never-begun")as none:
            self.call("build_work",{"action":"status","broker_id":"never-begun"})
        # #371: the kind names the mistake, not "unsupported", on a draft read too.
        with self.assertRaisesRegex(ValueError,"omit broker_id for published source")as read:
            self.call("file_read",{"path":"docs/first.md","broker_id":bid})
        self.assertEqual([fixtures.host.rejection_kind(caught.exception,str(caught.exception))for caught in(other,none,read)],
                         ["other_chat_task","not_found","other_chat_task"])

    def test_stale_digest_and_spent_request_id_name_the_remedy(self):
        first=self.write_new();bid=first["broker_id"]
        args={"path":"docs/first.md","content":"changed\n","broker_id":bid,"request_id":"automatic-spent-request"}
        with self.assertRaisesRegex(ValueError,r"current expected_inputs_sha256 is [0-9a-f]{64}"):self.call("file_write",{**args,"expected_inputs_sha256":"0"*64})
        # The stale refusal changed nothing, so the corrected call reuses its request ID; once it took effect the ID is spent.
        written=self.call("file_write",{**args,"expected_inputs_sha256":first["workspace_inputs_sha256"]})
        with self.assertRaisesRegex(ValueError,"send the corrected call with a new request_id"):self.call("file_write",{**args,"content":"again\n","expected_inputs_sha256":written["workspace_inputs_sha256"]})

    def test_preflight_names_the_unsupported_field_and_accepts_either_selector(self):
        begun=self.begin_new("preflight-selector","automatic-preflight-begin")
        bid=begun["broker_id"]
        written=self.call("file_write",{"path":"docs/preflight.md","content":"x\n","broker_id":bid,"request_id":"automatic-preflight-write","expected_inputs_sha256":self.digest(begun)})
        with self.assertRaisesRegex(ValueError,"remove expected_inputs_sha256"):self.call("build_work",{"action":"preflight","broker_id":bid,"expected_inputs_sha256":written["workspace_inputs_sha256"]})
        self.assertEqual(self.call("build_work",{"action":"preflight","broker_id":bid})["task_id"],bid)
        self.assertEqual(self.call("build_work",{"action":"preflight","task_id":bid})["task_id"],bid)

    def test_new_write_receipt_replays_after_closure_without_reopening(self):
        begun=self.begin_new("closure-replay","automatic-closure-begin")
        args={"path":"docs/first.md","content":"first\n","broker_id":begun["broker_id"],"request_id":"automatic-first-write",
            "expected_inputs_sha256":self.digest(begun)}
        first=self.call("file_write",args);item=next(i for i in self.broker.work.values()if i["task_id"]==first["broker_id"])
        item["status"]="closed";self.broker._save_work();count=len(self.broker.work)
        again=self.call("file_write",args)
        self.assertEqual(again["broker_id"],first["broker_id"]);self.assertEqual(again["file_request_sha256"],first["file_request_sha256"])
        self.assertEqual(item["status"],"closed");self.assertEqual(len(self.broker.work),count)

    def test_begin_creates_labelled_work_and_becomes_current(self):
        begun=self.begin_new("separate-outcome","automatic-explicit-begin")
        self.assertEqual(begun["broker_id"],"separate-outcome")
        self.assertEqual(self.call("build_work",{"action":"review"})["broker_id"],"separate-outcome")

class FrontendAggregateBudgetTests(unittest.TestCase):
 def test_selected_serial_fixture_budget_is_bounded(self):
  self.assertEqual(fixtures.host.Runner.ui_test_timeout([]),540)
  self.assertEqual(fixtures.host.Runner.ui_test_timeout(["fixture"]*10),690)
  self.assertEqual(fixtures.host.Runner.ui_test_timeout(["fixture"]*256,{"build_settings":{"page_test_minutes":45}}),2700)
  self.assertEqual(fixtures.host.Runner.ui_test_timeout([],{"build_settings":{"page_test_file_seconds":600}}),900)
  self.assertEqual(fixtures.host.Runner.ui_test_timeout(["fixture"]*256),1800)  # 108 files took 701 s at four at once

class PublicationWaitUnitTests(unittest.TestCase):
 def setUp(self):
  import threading
  self.saved=[];self.broker=types.SimpleNamespace(lock=threading.RLock(),deploy_lock=threading.RLock(),stopping=False,job_cancellations={},_batch_lease=lambda job:None,_save=lambda job:self.saved.append(json.loads(json.dumps(job))))
  self.pub=fixtures.host.ui_publication_module.UIPublication(self.broker,None,None,None,None,None);self.pub.wait_timeout=.2
  self.job={"job_id":str(uuid.uuid4()),"lease_until":time.time()+60,"preparation":{}}
 def occupy(self):
  import threading
  held=threading.Event();release=threading.Event()
  def owner():
   self.broker.deploy_lock.acquire();self.pub.holder={"job_id":"known-owner","since":time.time()};held.set();release.wait(3);self.pub.holder=None;self.broker.deploy_lock.release()
  worker=threading.Thread(target=owner);worker.start();self.assertTrue(held.wait(1));self.addCleanup(worker.join,3);self.addCleanup(release.set);return release
 def test_a_wait_past_the_old_limit_goes_on_and_gets_the_lock_by_itself(self):
  """#1059: it gave up after wait_timeout and the release stayed paused until somebody resumed it."""
  import threading
  release=self.occupy();self.pub.wait_timeout=.05
  timer=threading.Timer(.4,release.set);timer.start();self.addCleanup(timer.cancel)
  self.pub.acquire(self.job)
  shown=[row["publication_wait"]for row in self.saved if row["publication_wait"]["state"]=="waiting"]
  self.assertEqual(shown[0]["owner"]["job_id"],"known-owner");self.assertNotIn("deadline_at",shown[0])
  self.assertEqual(self.job["publication_wait"]["state"],"acquired");self.assertGreater(self.job["publication_wait"]["elapsed_seconds"],.3)
  self.assertNotIn("status",self.job);self.pub.release_locks(None)
 def test_the_end_of_its_lease_still_ends_a_wait_without_a_limit(self):
  self.occupy();self.job["lease_until"]=time.time()+.1
  with self.assertRaisesRegex(PermissionError,"authorization expired"):self.pub.acquire(self.job)
 def test_cancel_waiting_and_release_owner_unchanged(self):
  import threading
  self.occupy();event=threading.Event();self.broker.job_cancellations[self.job["job_id"]]=event
  timer=threading.Timer(.03,event.set);timer.start()
  with self.assertRaisesRegex(PermissionError,"cancelled"):self.pub.acquire(self.job)
  timer.join();self.assertEqual(self.job["publication_wait"]["state"],"cancelled");self.assertEqual(self.pub.holder["job_id"],"known-owner")
 def test_wait_never_holds_authority_and_inverse_order_fails_fast(self):
  def probe():
   self.assertFalse(self.broker.lock._is_owned());return True
  self.pub.wait_for(self.job,"boot_effect_lease",probe)
  with self.broker.lock:
   with self.assertRaisesRegex(RuntimeError,"authority lock"):self.pub.acquire(self.job)
 def test_boot_cleanup_error_does_not_strand_publication(self):
  self.pub.acquire(self.job)
  class Broken:
   def __exit__(self,*args):raise RuntimeError("cleanup failed")
  with self.assertRaisesRegex(RuntimeError,"cleanup failed"):self.pub.release_locks(Broken())
  self.pub.acquire(self.job);self.pub.release_locks(None)
 def test_receipt_error_after_acquisition_does_not_leak(self):
  release=self.occupy();self.pub.wait_timeout=1
  def save(job):
   if job.get("publication_wait",{}).get("state")=="waiting":release.set()
   if job.get("publication_wait",{}).get("state")=="acquired":raise RuntimeError("receipt error")
  self.broker._save=save
  with self.assertRaisesRegex(RuntimeError,"receipt error"):self.pub.acquire(self.job)
  self.broker._save=lambda job:None;self.pub.acquire(self.job);self.pub.release_locks(None)
 def test_boot_file_wait_is_bounded_and_closes_its_descriptor(self):
  import fcntl,os
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory()as folder:
   root=Path(folder);path=root/"boot-supervisor/effects.lock";path.parent.mkdir();path.touch();path.chmod(0o644)
   held=os.open(path,os.O_RDONLY);fcntl.flock(held,fcntl.LOCK_EX);self.broker.ui_publication=self.pub
   real_stat=os.fstat;real_close=os.close
   def root_owned(fd):
    v=real_stat(fd);return types.SimpleNamespace(st_mode=v.st_mode,st_uid=0,st_nlink=v.st_nlink)
   try:
    with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"install_root":str(root/"installation")}),patch.object(fixtures.host.os,"fstat",side_effect=root_owned),patch.object(fixtures.host.os,"close",wraps=real_close)as closed:
     with self.assertRaises(fixtures.host.ui_publication_module.PublicationWaitTimeout):
      with fixtures.host.Broker.boot_effect_lease(self.broker,job=self.job):pass
     self.assertEqual(self.job["publication_wait"]["resource"],"boot_effect_lease");self.assertEqual(closed.call_count,1)
     fcntl.flock(held,fcntl.LOCK_UN)
     with fixtures.host.Broker.boot_effect_lease(self.broker,job=self.job):pass
   finally:os.close(held)
 def test_the_others_let_a_job_with_its_own_turn_publish_first(self):
  import threading
  self.pub.turn="overtaken"
  timer=threading.Timer(.3,lambda:setattr(self.pub,"turn",None));timer.start();self.addCleanup(timer.cancel)
  self.pub.acquire(self.job)
  shown=[row["publication_wait"]for row in self.saved if row["publication_wait"]["state"]=="waiting"]
  self.assertEqual(shown[0]["owner"],{"job_id":"overtaken"});self.pub.release_locks(None)
  self.pub.turn="overtaken";self.pub.acquire({**self.job,"job_id":"overtaken"});self.pub.release_locks(None)
  self.pub.acquire(self.job,"capture_publication_base");self.pub.release_locks(None)  # only publishing waits
 def test_a_job_with_its_own_turn_passes_releases_that_waited_before_it(self):
  """Review of #938: a release that waited to publish stayed first in the line, so neither it nor the job with the turn went."""
  import threading
  waits={**self.job,"job_id":"waits","operation":"build_deploy"};own={**self.job,"job_id":"own"};done=[];self.pub.turn="own"
  waiter=threading.Thread(target=lambda:(self.pub.acquire(waits),done.append("waits"),self.pub.release_locks(None)),daemon=True);waiter.start()
  while not self.pub.line:time.sleep(.01)
  def rest():
   for job,purpose in((own,"capture_publication_base"),(own,"publication"),({**self.job,"job_id":"third"},"capture_publication_base")):
    self.pub.acquire(job,purpose);done.append(job["job_id"]);self.pub.release_locks(None)
   self.pub.turn=None
  other=threading.Thread(target=rest,daemon=True);other.start();other.join(10);waiter.join(10)
  self.assertEqual(done,["own","own","third","waits"])
 def overtaken(self,every_time):
  """_admit for a job whose base moves during every preparation, until (unless every_time) the others let it go first."""
  from unittest.mock import MagicMock
  pub,turns,releases=self.pub,[],iter(range(10**6));revision=[0]
  broker=pub.broker=MagicMock();broker.lock=self.broker.lock;broker.deploy_lock=self.broker.deploy_lock;broker.stopping=False;broker.job_cancellations={}
  broker._unresolved_release_error.return_value=None;broker._rebase_after_ui.side_effect=lambda job,blob,**k:blob
  broker.runner.current_asset_id.side_effect=lambda:revision[0]
  def stage(*a,**k):
   turns.append(pub.turn)
   if every_time or pub.turn is None:revision[0]=next(releases)+1
   return Path("/prepared/job")
  broker.runner.stage_assets.side_effect=stage
  pub.validate=lambda blob:["digest"];pub.release=MagicMock();pub.assets=Path("/assets");pub.policy=MagicMock();pub.policy.dependencies.return_value={"sha256":"x"}
  pub.runtime=lambda:{}
  broker._sync_job.return_value=False  # the preparation that counts: stops there, before any effect
  job={**self.job,"operation":"host_service_deploy","inputs_sha256":"digest","release_root":"/release"}
  return pub.admit(job,b"source"),job,turns
 def test_a_release_overtaken_twice_gets_its_own_turn(self):
  """#938: a page release passed its tests three times, was overtaken each time, and paused for a person."""
  result,job,turns=self.overtaken(False)
  self.assertEqual((result,turns),(None,[None,None,job["job_id"]]));self.assertNotEqual(job.get("status"),"needs_decision")
  self.assertEqual(len(job["preparation"]["stale_attempts"]),2);self.assertIsNone(self.pub.turn)
 def test_a_running_release_that_no_longer_merges_is_told_before_it_publishes(self):
  """#761: a docs release changed one of its lines while it built, and it failed at publication after 37 minutes."""
  host=fixtures.host;told=[]
  with tempfile.TemporaryDirectory()as folder:
   jobs={}
   for name,extra in(("running",{"status":"running"}),("queued",{"status":"queued"}),("publishing",{"status":"running","effects_started":True})):
    jobs[name]={"job_id":name,"task_id":"task-"+name,"operation":"build_deploy","isolated":True,**extra}
    (Path(folder)/name).mkdir()
    for part in("base.tar","task.tar"):(Path(folder)/name/part).write_bytes(b"")
   broker=types.SimpleNamespace(lock=self.broker.lock,jobs=jobs,state=Path(folder),work={name:{"task_id":"task-"+name}for name in jobs},
    _save=lambda job:None,_draft_notice=lambda item,text:told.append((item["task_id"],text)))
   conflict=host.release.SourceConflict.__new__(host.release.SourceConflict);conflict.conflicts=[{"path":"docs/a.md"}]
   with patch.object(host.release,"candidate",side_effect=conflict),patch.object(host.release,"new_conflicts",return_value=([1],{})),patch.object(host.release,"conflict_places",return_value="docs/a.md line 3"):
    host.Broker._check_queued_releases(broker,{"task_id":"docs-task"},b"",None,[])
  self.assertEqual([task for task,_ in told],["task-running","task-queued"])
  self.assertIn("will fail when it publishes",told[0][1]);self.assertIn("will not merge at its turn",told[1][1])
 def test_a_base_that_never_rests_still_ends_in_a_question(self):
  result,job,turns=self.overtaken(True)
  self.assertEqual((result,len(turns),job["status"],self.pub.turn),(None,fixtures.host.ui_publication_module.MAX_ATTEMPTS,"needs_decision",None))
  self.assertIn("buildctl decide",job["reason"])
 def test_timeout_is_resumable_without_effects(self):
  self.pub._admit=lambda *args:self.pub.wait_for(self.job,"boot_effect_lease",lambda:False)
  self.assertIsNone(self.pub.admit(self.job,b"source"));self.assertEqual(self.job["status"],"needs_decision");self.assertFalse(self.job.get("effects_started"))

class ServedUiVerificationTests(unittest.TestCase):
 """After a UI switch public files must serve the frozen bytes and administrator files the anonymous 404."""
 def check(self,admin_status):
  import http.server,threading
  class Handler(http.server.BaseHTTPRequestHandler):
   def log_message(self,*args):pass
   def do_GET(self):
    body={"/ui/a.css":b"a{}","/ui/main-panel/Administrator/b.js":b"b()"}.get(self.path)
    status=admin_status if self.path.startswith("/ui/main-panel/Administrator/") else 200 if body else 404
    self.send_response(status);self.end_headers()
    if status==200:self.wfile.write(body or b"")
  server=http.server.ThreadingHTTPServer(("127.0.0.1",0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
  try:
   with tempfile.TemporaryDirectory() as root:
    current=Path(root)/"current"/"v3"/"ui"
    (current/"main-panel"/"Administrator").mkdir(parents=True)
    (current/"a.css").write_bytes(b"a{}");(current/"main-panel"/"Administrator"/"b.js").write_bytes(b"b()")
    with patch.object(fixtures.host,"ASSET_ROOT",Path(root)),patch.dict(fixtures.host.CONFIG,{"bind_address":"127.0.0.1","port":server.server_address[1]}):
     fixtures.host.Runner.verify_ui(None,["v3/ui/a.css","v3/ui/main-panel/Administrator/b.js"])
  finally:server.shutdown();server.server_close()
 def test_administrator_files_must_be_refused_anonymously(self):
  self.check(404)
  with self.assertRaisesRegex(RuntimeError,"administrator UI file served without sign-in"):self.check(200)

class AppShellVerificationTests(unittest.TestCase):
 frozen=b'<html><head><title>WebAgent</title>\n<link rel="manifest" href="/m.json">\n</head><body></body></html>'
 block=(b'<meta name="description" content="WebAgent">\n<meta property="og:title" content="WebAgent">\n'
        b'<link rel="canonical" href="https://dev.webagent.live/app">\n<script type="application/ld+json">{"@type":"WebApplication"}</script>')
 def served(self,block=None):
  marker=self.frozen.index(b"</title>")+8
  return self.frozen[:marker]+b"\n"+(self.block if block is None else block)+self.frozen[marker:]
 def test_exact_shell_or_one_bounded_seo_block_after_title(self):
  match=fixtures.host.Runner.shell_matches
  self.assertTrue(match(self.frozen,self.frozen));self.assertTrue(match(self.frozen,self.served()))
 def test_anything_else_fails_like_a_byte_mismatch(self):
  match=fixtures.host.Runner.shell_matches;block=self.block
  for body in [self.served(block.replace(b"</script>",b"</script><script>alert(1)</script>")),
               self.served(block.replace(b'<script type="application/ld+json">',b"<script>")),
               self.served(block.replace(b'{"@type"',b'<img src=x onerror=1>{"@type"')),
               self.served(b'<meta name="description" content="x"><iframe src="/"></iframe><script type="application/ld+json">{}</script>'),
               self.served(b'<meta name="keywords" content="x"><script type="application/ld+json">{}</script>'),
               self.served(block+b"\n"+block),
               self.served(b'<meta name="description" content="'+b"x"*(16*1024)+b'"><script type="application/ld+json">{}</script>'),
               self.served()[:-4]+b"XXXX",
               self.frozen.replace(b"<head>",b"<head>"+self.block)]:
   self.assertFalse(match(self.frozen,body))
  self.assertFalse(match(b"<html>no title</html>",b"<html>no title</html>"+block))

class ThreadStackDumpTests(unittest.TestCase):
 def test_stack_dump_names_every_thread_and_keeps_the_newest(self):
  with tempfile.TemporaryDirectory()as folder:
   target=Path(folder)/"diagnostics"
   first=fixtures.host.write_thread_stacks(target,keep=2)
   text=Path(first["path"]).read_text()
   self.assertIn("--- thread MainThread",text);self.assertIn("test_stack_dump_names_every_thread_and_keeps_the_newest",text)
   self.assertGreaterEqual(first["threads"],1);self.assertEqual(oct(Path(first["path"]).stat().st_mode&0o777),"0o600")
   for _ in range(3):fixtures.host.write_thread_stacks(target,keep=2);time.sleep(.002)
   self.assertEqual(len(list(target.glob("stacks-*.txt"))),2)

class SameJobPhaseOverlapTests(unittest.TestCase):
 def test_phases_of_one_job_share_a_component_while_other_jobs_wait(self):
  from test_scheduler_resources import Fake,G
  with tempfile.TemporaryDirectory()as folder:
   runner=Fake();scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce"},sampler=lambda:{"available":20*G,"total":24*G,"pressure":{}})
   runner.resource_progress=lambda job:None
   job={"job_id":"engine-job","lease_until":time.time()+60,"artifact_component":"engine"}
   scheduler.enter("suite",job,"test","engine:rust1.90:test","test",timeout=.2)
   scheduler.enter("linked",job,"compile_linked","engine:rust1.90:linked-release","engine",timeout=.2)
   try:
    other={"job_id":"other-job","lease_until":time.time()+60,"artifact_component":"engine"}
    with self.assertRaisesRegex(TimeoutError,"component_busy"):scheduler.enter("other",other,"compile_test","engine:rust1.90:compile_test","engine",timeout=.02)
   finally:scheduler.finish("suite",True);scheduler.finish("linked",True)
 def test_an_early_phase_never_waits_keeps_two_places_and_is_parked_first(self):
  from test_scheduler_resources import Fake,G
  with tempfile.TemporaryDirectory()as folder:
   runner=Fake();scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce","max_phases":4},sampler=lambda:{"available":20*G,"total":24*G,"pressure":{}})
   runner.resource_progress=lambda job:None
   job={"job_id":"release-job","lease_until":time.time()+60,"artifact_component":"engine","priority":0}
   scheduler.enter("release",job,"compile_release","engine:rust1.90:release","engine",timeout=.2)
   try:
    # One place busy, two stay free: the early component compile is admitted at a lower priority.
    scheduler.enter("early",job,"plugin_compile","plugin:rust1.90:engine-model-discovery","plugin",timeout=.2,early=True)
    self.assertTrue(scheduler.rows["early"]["early"]);self.assertLess(scheduler.rows["early"]["priority"],scheduler.rows["release"]["priority"])
    # Under memory pressure the parking order (priority first) picks the early phase before the release compile.
    order=sorted(("release","early"),key=lambda n:(scheduler.rows[n]["priority"],-scheduler.rows[n]["metrics"].get("memory",0),-scheduler.rows[n]["started"]))
    self.assertEqual(order[0],"early")
    scheduler.finish("early",True)
    # With the suite running too, an early phase would leave fewer than two places: deferred at once, no wait.
    scheduler.enter("suite",job,"test","engine:rust1.90:test","test",timeout=.2)
    started=time.monotonic()
    with self.assertRaises(fixtures.host.resource_module.EarlyDeferred):
     scheduler.enter("late",job,"plugin_compile","plugin:rust1.90:engine-model-discovery","plugin",timeout=5,early=True)
    self.assertLess(time.monotonic()-started,1);self.assertNotIn("late",scheduler.rows)
    scheduler.finish("suite",True)
   finally:scheduler.finish("release",True)
 def test_a_check_admits_beside_a_release_engine_phase(self):
  from test_scheduler_resources import Fake,G
  with tempfile.TemporaryDirectory()as folder:
   runner=Fake();scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce"},sampler=lambda:{"available":20*G,"total":24*G,"pressure":{}})
   runner.resource_progress=lambda job:None
   release={"job_id":"release-job","lease_until":time.time()+60,"artifact_component":"engine"}
   check={"job_id":"check-job","lease_until":time.time()+60,"artifact_component":"engine-check"}
   scheduler.enter("release",release,"compile_release","engine:rust1.90:release","engine",timeout=.2)
   scheduler.enter("check",check,"compile_test","engine:rust1.90:compile_test","engine",timeout=.2)
   try:
    # Checks of different tasks run their phases side by side (README: engine-check is a shared component);
    # the max_rust_checks pool and memory/CPU admission bound them, not one phase at a time.
    second={"job_id":"second-check","lease_until":time.time()+60,"artifact_component":"engine-check"}
    scheduler.enter("second",second,"compile_test","engine:rust1.90:compile_test","engine",timeout=.2)
    self.assertEqual("admitted",scheduler.rows["second"]["state"])
    # A second release still waits for the release engine.
    other={"job_id":"other-release","lease_until":time.time()+60,"artifact_component":"engine"}
    with self.assertRaisesRegex(TimeoutError,"component_busy"):scheduler.enter("other",other,"compile_release","engine:rust1.90:release","engine",timeout=.02)
   finally:scheduler.finish("release",True);scheduler.finish("check",True);scheduler.finish("second",True)
 def test_a_check_queued_behind_a_running_holder_keeps_waiting_and_names_its_task(self):
  import threading
  from test_scheduler_resources import Fake,G
  with tempfile.TemporaryDirectory()as folder:
   runner=Fake();scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce"},sampler=lambda:{"available":20*G,"total":24*G,"pressure":{}})
   runner.resource_progress=lambda job:None
   # An exclusive component (the release engine); checks share engine-check side by side.
   holder={"job_id":"holder-job","task_id":"holder-task","lease_until":time.time()+60,"artifact_component":"engine"}
   scheduler.enter("holder",holder,"compile_test","engine:rust1.90:compile_test","engine",timeout=.2)
   with scheduler.condition:scheduler.rows["holder"]["state"]="running"
   queued={"job_id":"queued-job","task_id":"queued-task","lease_until":time.time()+60,"artifact_component":"engine"}
   outcome=[]
   def run():
    try:scheduler.enter("queued",queued,"compile_test","engine:rust1.90:compile_test","engine",timeout=.05);outcome.append("admitted")
    except BaseException as error:outcome.append(error)
   thread=threading.Thread(target=run);thread.start()
   try:
    time.sleep(.4)
    self.assertEqual(outcome,[])
    waiting=queued["resource_waiting"];self.assertEqual(waiting["reason"],"component_busy")
    self.assertEqual(waiting["owners"][0]["task_id"],"holder-task")
    # A phase under one fixed end time (the comparison with the base, #689) gives up on time, and stops no check for room.
    runner.job_context=types.SimpleNamespace(phase_deadline=time.monotonic()+.2);started=time.monotonic()
    late={"job_id":"late-job","lease_until":time.time()+60,"artifact_component":"engine","operation":"build_deploy"}
    with unittest.mock.patch.object(scheduler,"preempt_victims",side_effect=AssertionError("asked for checks to stop")):
     with self.assertRaisesRegex(TimeoutError,"component_busy"):scheduler.enter("late",late,"test","engine:rust1.90:base-compare","test",timeout=.2)
    self.assertLess(time.monotonic()-started,3)
   finally:scheduler.finish("holder",True);thread.join(5)
   self.assertEqual(outcome,["admitted"]);scheduler.finish("queued",True);scheduler.close()
 def test_a_headroom_wait_times_out_on_its_own_deadline_while_another_job_runs(self):
  import threading
  from test_scheduler_resources import Fake,G
  with tempfile.TemporaryDirectory()as folder:
   host={"available":20*G,"total":24*G,"pressure":{}}
   runner=Fake();scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce"},sampler=lambda:dict(host))
   runner.resource_progress=lambda job:None
   other={"job_id":"other-job","task_id":"other-task","lease_until":time.time()+60,"artifact_component":"other-component"}
   scheduler.enter("other",other,"compile_test","engine:rust1.90:compile_test","engine",timeout=.2)
   with scheduler.condition:scheduler.rows["other"]["state"]="running"
   host["available"]=1*G
   with scheduler.condition:scheduler.host["available"]=1*G
   queued={"job_id":"queued-job","task_id":"queued-task","lease_until":time.time()+60,"artifact_component":"engine-check"}
   outcome=[]
   def run():
    try:scheduler.enter("queued",queued,"compile_test","engine:rust1.90:compile_test","engine",timeout=.05);outcome.append("admitted")
    except BaseException as error:outcome.append(error)
   thread=threading.Thread(target=run);thread.start()
   try:
    thread.join(5)
    self.assertEqual(scheduler.rows["other"]["state"],"running")
   finally:scheduler.finish("other",True)
   self.assertEqual(len(outcome),1);self.assertIsInstance(outcome[0],TimeoutError);self.assertIn("headroom",str(outcome[0]))
   scheduler.close()
 def test_engine_component_tests_publish_through_the_host_lane(self):
  _,allowed=fixtures.host.Broker.host_source_scope(None)
  self.assertIn("v3/tests/test_engine_components.py",allowed)
  self.assertIn("v3/tests/test_build_lifecycle_entry.py",allowed)
 def test_a_sidekick_only_broker_change_publishes_through_the_host_lane(self):
  # 12-20: sidekick.py is installed with the broker; a change to it alone must not rebuild app images.
  review,allowed=fixtures.host.Broker.host_source_scope(None)
  self.assertIn("sidekick.py",review);self.assertIn("v3/build-service/sidekick.py",allowed)
 def test_receipt_save_retries_a_snapshot_changed_by_an_overlapping_phase(self):
  from unittest.mock import patch
  with tempfile.TemporaryDirectory()as folder:
   broker=types.SimpleNamespace(state=Path(folder));job={"job_id":"overlap"}
   real=fixtures.host.canonical
   with patch.object(fixtures.host,"canonical",side_effect=[RuntimeError("dictionary changed size during iteration"),real({"job_id":"overlap"})]):
    fixtures.host.Broker._save(broker,job)
   self.assertEqual(json.loads((Path(folder)/"overlap.json").read_text()),{"job_id":"overlap"})

class BrowserAdmissionReceiptTests(unittest.TestCase):
 def test_owner_timeout_and_cancelled_wait_receipts_are_retained(self):
  import threading
  from test_scheduler_resources import Fake,G
  with tempfile.TemporaryDirectory()as folder:
   runner=Fake();scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce"},sampler=lambda:{"available":20*G,"total":24*G,"pressure":{}})
   runner.resource_progress=lambda job:None
   try:
    scheduler.enter("first",{"job_id":"first","lease_until":time.time()+60},"ui_test","ui-profile","ui_test",timeout=.2)
    job={"job_id":"second","lease_until":time.time()+60}
    with self.assertRaisesRegex(TimeoutError,"component_busy"):scheduler.enter("second",job,"ui_test","ui-profile","ui_test",timeout=.02)
    self.assertEqual(job["phase"],"waiting_frontend_admission");self.assertEqual(job["last_resource_wait"]["owners"][0]["job_id"],"first");self.assertEqual(job["last_resource_wait"]["state"],"timed_out")
    job={"job_id":"third","lease_until":time.time()+60};timer=threading.Timer(.02,lambda:job.update(revoked=True));timer.start()
    with self.assertRaises(PermissionError):scheduler.enter("third",job,"ui_test","ui-profile","ui_test",timeout=1)
    timer.join();self.assertEqual(job["last_resource_wait"]["state"],"cancelled")
    scheduler.finish("first",True);job={"job_id":"fourth","lease_until":time.time()+60};scheduler.enter("fourth",job,"ui_test","ui-profile","ui_test",timeout=.1);scheduler.finish("fourth",True)
   finally:scheduler.close()

class AdmissionCleanupTests(unittest.TestCase):
 def test_failed_receipt_does_not_keep_admission_or_disk_reservation(self):
  from test_scheduler_resources import Fake,G
  from unittest.mock import Mock
  with tempfile.TemporaryDirectory()as folder:
   runner=Fake();runner.resource_progress=Mock(side_effect=RuntimeError("receipt error"));runner.disk_finish=Mock()
   scheduler=fixtures.host.resource_module.Resources(folder,runner,{"mode":"enforce"},sampler=lambda:{"available":20*G,"total":24*G,"pressure":{}})
   try:
    with self.assertRaisesRegex(RuntimeError,"receipt error"):scheduler.enter("phase",{"job_id":"job"},"ui_test","ui-profile","ui_test",timeout=.1)
    self.assertEqual(scheduler.rows["phase"]["state"],"failed");runner.disk_finish.assert_called_once_with("phase")
    runner.resource_progress=Mock();scheduler.enter("next",{"job_id":"next"},"ui_test","ui-profile","ui_test",timeout=.1);scheduler.finish("next",True)
   finally:scheduler.close()
 def test_admission_timeout_pauses_but_execution_timeout_fails(self):
  broker=types.SimpleNamespace(lock=__import__("threading").RLock(),_save=lambda job:None)
  pub=fixtures.host.ui_publication_module.UIPublication(broker,None,None,None,None,None)
  def fail(*args):raise fixtures.host.resource_module.AdmissionTimeout("browser admission timed out")
  pub._admit=fail;job={"job_id":"test"};self.assertIsNone(pub.admit(job,b"source"));self.assertEqual(job["status"],"needs_decision")
  def execution(*args):raise TimeoutError("fixed build task timeout")
  pub._admit=execution
  with self.assertRaisesRegex(TimeoutError,"fixed build"):pub.admit({"job_id":"test"},b"source")


class ClearPendingRequestsTests(unittest.TestCase):
    """Withdraw a terminal proposal's queued intent without touching frozen source."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown= _base.tearDown
    call= _base.call
    begin= _base.begin
    action= _base.action
    def fixture(self):
        holder=self.begin("pending-holder");item=self.begin("pending-terminal")
        store=self.broker.scheduler.store;owner=self.broker.scheduler.owner(self.trusted,self.workspace)
        def acquire(i,r):
            v=store.get(i["key"])
            return store.acquire(i["key"],owner,v["revision"],v["epoch"],["module:engine"],r)
        acquire(holder,"holder-acquire");self.assertFalse(acquire(item,"terminal-wait")["acquired"])
        item.update(status="closed",job_id="cancelled-job")
        self.broker.jobs["cancelled-job"]={"job_id":"cancelled-job","ownership_id":item["key"],"status":"cancelled"}
        self.broker._save_work()
        return item,store.get(item["key"])
    def test_preserves_source_generation_evidence_state_and_retries(self):
        item,before=self.fixture();tree=Path(item["workspace_path"]).parent
        source=self.broker.scheduler_task_snapshot(tree);baseline=(tree/"baseline.tar").read_bytes()
        result,request=self.action(item["task_id"],"clear_pending_requests",reason="Import successor")
        self.assertEqual(result["requested"],[]);self.assertEqual(result["scopes"],[])
        for k in ("generation","evidence","state","heartbeat","owner"):
            self.assertEqual(result[k],before[k],k)
        self.assertEqual(result["epoch"],before["epoch"]+1)
        self.assertEqual(self.call("build_work",request),result)
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),source)
        self.assertEqual((tree/"baseline.tar").read_bytes(),baseline)
        self.assertEqual(item["status"],"closed");self.assertEqual(item["job_id"],"cancelled-job")
        with self.assertRaisesRegex(ValueError,"reused"):
            self.call("build_work",{**request,"reason":"changed"})
    def test_rejects_open_active_uncertain_and_effectful_tasks(self):
        item,before=self.fixture();job=self.broker.jobs["cancelled-job"]
        item["status"]="open"
        with self.assertRaisesRegex(ValueError,"Closed"):self.action(item["task_id"],"clear_pending_requests",reason="withdraw")
        item["status"]="closed"
        # A job that ran a stage; an interruption before any deployment effect counts as failed (cleared below).
        job["execution_history"]=[{"phase":"build"}]
        for status in ("queued","running","uncertain","needs_decision"):
            job["status"]=status
            with self.assertRaisesRegex(ValueError,"execution"):self.action(item["task_id"],"clear_pending_requests",reason="withdraw")
        job.update(status="failed",effects_started=True)
        with self.assertRaisesRegex(ValueError,"effects"):self.action(item["task_id"],"clear_pending_requests",reason="withdraw")
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),before)
    def test_rejects_held_scopes_and_stale_or_foreign_owner(self):
        item,before=self.fixture()
        request={"task_id":item["task_id"],"action":"clear_pending_requests","request_id":"stale-clear","expected_revision":before["revision"]-1,"expected_epoch":before["epoch"],"reason":"withdraw"}
        with self.assertRaisesRegex(ValueError,"Stale"):self.call("build_work",request)
        with patch.dict(self.trusted,user_id="other-owner"):
            with self.assertRaises(ValueError):self.action(item["task_id"],"clear_pending_requests",reason="withdraw")
        # A separate closed fixture with held scopes must use normal release instead.
        holder=next(i for i in self.broker.work.values()if i["task_id"]=="pending-holder")
        holder.update(status="closed");self.broker.jobs["held-job"]={"ownership_id":holder["key"],"status":"cancelled"}
        with self.assertRaisesRegex(ValueError,"held claims"):self.action(holder["task_id"],"clear_pending_requests",reason="withdraw")
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),before)
    def test_commit_then_journal_failure_replays_without_second_mutation(self):
        item,before=self.fixture();write=self.broker.scheduler.write_record
        def fail_done(path,record):
            if record.get("state")=="done":raise OSError("lost response")
            return write(path,record)
        request={"task_id":item["task_id"],"action":"clear_pending_requests","request_id":"lost-clear","expected_revision":before["revision"],"expected_epoch":before["epoch"],"reason":"withdraw"}
        with patch.object(self.broker.scheduler,"write_record",side_effect=fail_done):
            with self.assertRaises(OSError):self.call("build_work",request)
        after=self.broker.scheduler.store.get(item["key"])
        self.assertEqual(self.call("build_work",request),after)
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),after)
    def test_restart_preserves_receipt_and_clear_does_not_resurrect_orphan(self):
        item,before=self.fixture();store=self.broker.scheduler.store
        with store.transaction()as db:store.update(db,store.get(item["key"],db),state="orphaned")
        result,request=self.action(item["task_id"],"clear_pending_requests",reason="withdraw")
        reopened=type(store)(store.path)
        self.assertEqual(reopened.get(item["key"]),result);self.assertEqual(result["state"],"orphaned")
        self.assertEqual(self.call("build_work",request),result)

class FailedReleaseLifecycleTests(unittest.TestCase):
    """A failed release keeps its claims for a bounded fix window; terminal tasks never block others."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    action=_base.action
    write=_base.write
    def failed(self,label="failed-release",status="failed",**job):
        item=self.begin(label);self.write(item,"README.md",label+"\n")
        job_id=str(uuid.uuid4());store=self.broker.scheduler.store
        self.broker.jobs[job_id]={"job_id":job_id,"ownership_id":item["key"],"task_id":item["task_id"],"status":status,
            "effects_started":False,"finished_at":store.clock(),**job}
        item.update(status="closed",job_id=job_id);self.broker._save_work()
        return item,store.get(item["key"])
    def test_failed_release_status_names_the_reopen_values(self):
        item,before=self.failed(label="failed-view")
        view=self.broker._view(self.broker.jobs[item["job_id"]])
        self.assertIn("expected_revision %s, expected_epoch %s"%(before["revision"],before["epoch"]),view["next_step"])
    def test_reopen_keeps_tree_and_claims_and_replays(self):
        item,before=self.failed();tree=Path(item["workspace_path"]).parent;item["issue_events"]=["begin"]
        source=self.broker.scheduler_task_snapshot(tree);failed=item["job_id"]
        result,request=self.action(item["task_id"],"reopen")
        self.assertEqual((result["status"],result["failed_job_id"],result["scopes"]),("open",failed,before["scopes"]))
        self.assertEqual((item["status"],item["failed_jobs"]),("open",[failed]));self.assertNotIn("job_id",item)
        self.assertEqual(item["issue_events"],["begun"])  # its issues are claimed again
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),source)
        self.assertEqual(self.call("build_work",request),result)
        with self.assertRaisesRegex(ValueError,"reopen"):self.action(item["task_id"],"reopen")
        self.write(item,"README.md","fixed\n")
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],before["scopes"])
    def test_reopen_refuses_effects_live_and_completed_jobs(self):
        item,before=self.failed();job=self.broker.jobs[item["job_id"]]
        for change in ({"effects_started":True},{"status":"running"},{"status":"uncertain"},{"status":"completed"}):
            job.update({"status":"failed","effects_started":False,**change})
            with self.assertRaisesRegex(ValueError,"reopen"):self.action(item["task_id"],"reopen")
        self.assertEqual(item["status"],"closed")
    def test_grace_window_then_heartbeat_loss_release_every_claim(self):
        item,before=self.failed();scheduler=self.broker.scheduler;store=scheduler.store
        scheduler.settle();self.assertEqual(store.get(item["key"])["scopes"],before["scopes"])
        with patch.object(store,"clock",return_value=store.clock()+scheduler.failure_grace+1):scheduler.settle()
        after=store.get(item["key"])
        self.assertEqual((after["state"],after["scopes"],after["requested"],after["epoch"]),("waiting",[],[],before["epoch"]+1))
        other,held=self.failed("orphaned-release")
        with store.transaction()as db:store.update(db,store.get(other["key"],db),state="orphaned")
        scheduler.settle();self.assertEqual(store.get(other["key"])["scopes"],[])
        # A reopened task reacquires its claims on the next apply.
        self.action(item["task_id"],"reopen");self.write(item,"README.md","fixed\n")
        self.assertEqual(store.get(item["key"])["state"],"owned")
    def test_orphans_keep_claims_until_taken_over(self):
        scheduler=self.broker.scheduler;store=scheduler.store
        item=self.begin("orphan-open");self.write(item,"README.md","open\n")
        before=store.get(item["key"])
        with store.transaction()as db:store.update(db,before,state="orphaned")
        # No timer frees them, however long the task stays silent.
        with patch.object(store,"clock",return_value=store.clock()+30*86400):scheduler.settle()
        self.assertEqual(store.get(item["key"])["scopes"],before["scopes"])
        # A claim row whose work record is gone can never resume and is released at once.
        self.broker.work.pop(item["key"],None);scheduler.settle()
        after=store.get(item["key"])
        self.assertEqual((after["state"],after["scopes"],after["epoch"]),("waiting",[],before["epoch"]+1))
    def test_owner_takes_over_a_live_task_at_once_with_a_warning(self):
        store=self.broker.scheduler.store
        item=self.begin("live-takeover");self.write(item,"README.md","mine\n")
        before=store.get(item["key"]);self.assertEqual(before["state"],"owned")
        # Another chat of the same user is warned that it interrupts live work; the task's own chat is not.
        other=str(uuid.uuid4())
        result=self.broker.handle({"name":"build_work","arguments":{"action":"take_over","task_id":"live-takeover","reason":"fixture takeover"},
                                   "trusted":{**self.trusted,"session_id":other},"workspace":other})
        self.assertTrue(result["taken_over"]);self.assertIn("active",result["warning"])
        self.assertEqual(result["scopes"],before["scopes"]);self.assertEqual(result["epoch"],before["epoch"]+1)
        self.assertNotIn("warning",self.broker.handle({"name":"build_work","arguments":{"action":"take_over","task_id":"live-takeover",
            "reason":"fixture takeover"},"trusted":{**self.trusted,"session_id":other},"workspace":other}))
        # Silent for a while: no warning.
        with store.transaction()as db:db.execute("UPDATE tasks SET heartbeat=? WHERE id=?",(store.clock()-600,item["key"]))
        self.assertNotIn("warning",self.call("build_work",{"action":"take_over","task_id":"live-takeover","reason":"fixture takeover"}))
        # The in-app tool adds request_id to every call; it never counts as an argument.
        self.assertTrue(self.call("build_work",{"action":"take_over","task_id":"live-takeover","reason":"fixture takeover","request_id":"takeover-req-1"})["taken_over"])
        status=self.call("build_work",{"action":"status","task_id":"live-takeover"})["own"][0]
        self.assertEqual(status["tree_hash"],item["key"])
    def test_reserve_on_an_orphaned_task_names_recover(self):
        store=self.broker.scheduler.store
        item=self.begin("orphan-reserve");self.write(item,"README.md","mine\n");value=store.get(item["key"])
        with store.transaction()as db:db.execute("UPDATE tasks SET state='orphaned' WHERE id=?",(item["key"],))
        with self.assertRaisesRegex(ValueError,"orphaned.*recover"):
            store.acquire(item["key"],value["owner"],value["revision"],value["epoch"],["path:docs/x.md"],"orphan-reserve-req")
    def test_waiting_task_names_its_blocker_and_how_to_clear_it(self):
        holder=self.begin("blocker-holder");self.write(holder,"Dockerfile","holder\n")
        waiter=self.begin("blocker-waiter")
        self.broker.scheduler.store.acquire(waiter["key"],self.broker.scheduler.store.get(waiter["key"])["owner"],
            self.broker.scheduler.store.get(waiter["key"])["revision"],waiter["ownership_epoch"],["module:workspace","path:README.md"],"blocker-fixture")
        rows=self.broker.scheduler.list(self.trusted,self.workspace,task_id="blocker-waiter")["tasks"]
        blocked=rows[0]["blocked_by"]
        self.assertEqual(blocked[0]["task"],"blocker-holder");self.assertIn("take_over",blocked[0]["clear_with"])
        self.assertGreaterEqual(blocked[0]["idle_seconds"],0)
    def test_owned_task_queued_for_more_claims_names_its_blocker(self):
        holder=self.begin("owned-holder");self.write(holder,"Dockerfile","holder\n")
        waiter=self.begin("owned-waiter");self.write(waiter,"docs/own.md","mine\n");store=self.broker.scheduler.store
        v=store.get(waiter["key"]);self.assertEqual(v["state"],"owned")
        self.assertFalse(store.acquire(waiter["key"],v["owner"],v["revision"],v["epoch"],["module:workspace","path:README.md"],"owned-wait")["acquired"])
        rows={r["label"]:r for r in self.broker.scheduler.list(self.trusted,self.workspace)["tasks"]}
        self.assertEqual([b["task"]for b in rows["owned-waiter"]["blocked_by"]],["owned-holder"])
        self.assertEqual(rows["owned-holder"]["waiting_behind"],1)
    def test_linked_sessions_name_only_the_callers_own_tasks_linked_by_a_shared_path_or_a_blocker(self):
        # path: claims are advisory; only the exclusive module:workspace claim (root build files) queues a task.
        holder=self.begin("sid-holder");self.write(holder,"README.md","holder\n");store=self.broker.scheduler.store
        h=store.get(holder["key"])
        self.assertTrue(store.acquire(holder["key"],h["owner"],h["revision"],h["epoch"],["module:workspace"],"sid-hold")["acquired"])
        # Docs hold only the shared advisory docs claim, so the overlap uses a code path.
        waiter=self.begin("sid-waiter");self.write(waiter,"tools/shared.txt","mine\n")
        v=store.get(waiter["key"])
        self.assertFalse(store.acquire(waiter["key"],v["owner"],v["revision"],v["epoch"],["module:workspace"],"sid-wait")["acquired"])
        overlap=self.begin("sid-overlap");self.write(overlap,"tools/shared.txt","theirs\n")
        alone=self.begin("sid-alone");self.write(alone,"tools/alone.txt","alone\n")
        works={}
        for task,sid in ((holder,"holder-session"),(overlap,"overlap-session"),(alone,"alone-session")):
            works[sid]=next(i for i in self.broker.work.values()if i.get("key")==task["key"])
            works[sid]["provenance"]={"origin":"webagent","session_id":sid,"session_name":sid}
        def linked():
            rows={r["label"]:r for r in self.broker.scheduler.list(self.trusted,self.workspace)["tasks"]}
            return rows["sid-waiter"]["linked_sessions"]
        # A blocker and a task sharing a draft path are linked; an unrelated task is not.
        self.assertEqual(linked(),["holder-session","overlap-session"])
        # Another user's task is never named, whatever links it.
        works["holder-session"]["user_id"]="another-user"
        self.assertEqual(linked(),["overlap-session"])
    def test_requested_status_says_which_paths_are_granted_and_which_are_blocked(self):
        """A claim-wait notice can name a partial grant path by path instead of claiming the whole request."""
        holder=self.begin("status-holder");self.write(holder,"Dockerfile","holder\n")
        waiter=self.begin("status-waiter");self.write(waiter,"tools/own.txt","mine\n");store=self.broker.scheduler.store
        value=store.get(waiter["key"])
        self.assertFalse(store.acquire(waiter["key"],value["owner"],value["revision"],value["epoch"],
            ["module:workspace","path:README.md"],"status-wait")["acquired"])
        row=self.broker.scheduler.list(self.trusted,self.workspace,task_id="status-waiter")["tasks"][0]
        status={item["scope"]:item for item in row["requested_status"]}
        self.assertTrue(status["path:tools/own.txt"]["granted"])
        # Path claims are advisory: only the exclusive module:workspace claim is blocked.
        self.assertEqual(status["path:README.md"]["blocked_by"],[])
        self.assertFalse(status["module:workspace"]["granted"])
        self.assertEqual([item["task"] for item in status["module:workspace"]["blocked_by"]],["status-holder"])
    def test_completed_release_keeps_claims_until_commit_release(self):
        item,before=self.failed(status="completed")
        with patch.object(self.broker.scheduler.store,"clock",return_value=time.time()+86400):self.broker.scheduler.settle()
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],before["scopes"])
    def test_closed_and_abandoned_tasks_drop_queued_requests_at_once(self):
        holder=self.begin("queue-holder");self.write(holder,"Dockerfile","holder\n")
        item=self.begin("queued-closed");store=self.broker.scheduler.store
        v=store.get(item["key"]);self.assertFalse(store.acquire(item["key"],v["owner"],v["revision"],v["epoch"],["module:workspace","path:README.md"],"queue-wait")["acquired"])
        item.update(status="closed",job_id="cancelled-queue-job")
        self.broker.jobs["cancelled-queue-job"]={"job_id":"cancelled-queue-job","ownership_id":item["key"],"status":"cancelled"}
        self.broker.scheduler.settle();self.assertEqual(store.get(item["key"])["requested"],[])
        abandoned=self.begin("queued-abandoned");v=store.get(abandoned["key"])
        store.acquire(abandoned["key"],v["owner"],v["revision"],v["epoch"],["module:workspace","path:README.md"],"queue-wait-2")
        abandoned["status"]="abandoned";self.broker.scheduler.settle()
        self.assertEqual((store.get(abandoned["key"])["state"],store.get(abandoned["key"])["requested"]),("abandoned",[]))
        self.assertTrue(store.get(holder["key"])["scopes"])
    def test_abandon_releases_claims_and_requests_in_one_call(self):
        item,before=self.failed()
        result=self.call("build_work",{"action":"abandon","task_id":item["task_id"]})
        self.assertEqual((result["status"],result["released_scopes"],result["cleared_requests"]),("abandoned",len(before["scopes"]),0))
        after=self.broker.scheduler.store.get(item["key"])
        self.assertEqual((after["state"],after["scopes"]),("abandoned",[]))
        opened=self.begin("abandon-open");self.write(opened,"docs/open.md","x\n")
        self.assertEqual(self.call("build_work",{"action":"abandon","task_id":"abandon-open"})["cleared_requests"],0)
        self.assertEqual(self.broker.scheduler.store.get(opened["key"])["scopes"],[])
        live,_=self.failed("abandon-live",status="running")
        with self.assertRaisesRegex(ValueError,"abandoned"):self.call("build_work",{"action":"abandon","task_id":"abandon-live"})
    def test_closed_task_with_adopted_uncertain_release_can_be_abandoned(self):
        item,before=self.failed("adopted-conflict",status="uncertain",effects_started=True)
        self.assertTrue(before["scopes"])
        with self.assertRaisesRegex(ValueError,"may be abandoned"):
            self.call("build_work",{"action":"abandon","task_id":"adopted-conflict"})
        self.broker.jobs[item["job_id"]]["operator_adopted_at"]=self.broker.scheduler.store.clock()
        result=self.call("build_work",{"action":"abandon","task_id":"adopted-conflict"})
        self.assertEqual(result["status"],"abandoned")
        after=self.broker.scheduler.store.get(item["key"])
        self.assertEqual((after["state"],after["scopes"]),("abandoned",[]))
    def test_administrator_abandons_another_callers_task(self):
        item,before=self.failed("foreign-failed")
        args={"action":"abandon","task_id":item["task_id"],"task_key":item["key"],"reason":"Clear a stuck task"}
        def as_user(user,arguments,administrator=True):
            other=str(uuid.uuid4())
            return self.broker.handle({"name":"build_work","arguments":arguments,"workspace":other,
                "trusted":{"user_id":user,"session_id":other,"administrator":administrator}})
        with self.assertRaisesRegex(PermissionError,"Administrator abandon"):as_user("someone",args,False)
        # The username alone grants nothing; only the runtime's role flag does.
        with self.assertRaisesRegex(PermissionError,"Administrator abandon"):as_user("admin",args,False)
        with self.assertRaisesRegex(ValueError,"task_key does not name"):as_user("admin",args|{"task_id":"other-task-01"})
        result=as_user("admin",args)
        self.assertEqual((result["status"],result["released_scopes"]),("abandoned",len(before["scopes"])))
        self.assertEqual(item["abandoned_by"],{"administrator":"admin","reason":"Clear a stuck task"})
        live,_=self.failed("foreign-live",status="running")
        with self.assertRaisesRegex(ValueError,"abandoned"):
            as_user("admin",{"action":"abandon","task_id":live["task_id"],"task_key":live["key"],"reason":"x"})
    def test_blockers_and_reservations_name_the_owning_session(self):
        self.call("build_work",{"action":"begin","task_id":"named-holder","summary":"Fix [origin=claude; session=Landing page and SEO]"})
        holder=next(i for i in self.broker.work.values()if i["task_id"]=="named-holder");self.write(holder,"Dockerfile","held\n")
        other=self.begin("blocked-writer")
        with self.assertRaises(ValueError)as caught:self.write(other,"Dockerfile","blocked\n")
        blockers=json.loads(str(caught.exception))["blockers"]
        self.assertEqual([(b["label"],b["session"])for b in blockers],[("named-holder","Landing page and SEO")])
        rows=self.call("build_work",{"action":"reservations"})["tasks"]
        self.assertEqual({r["label"]:r["session"]for r in rows}["named-holder"],"Landing page and SEO")
        self.assertIsNone({r["label"]:r["session"]for r in rows}["blocked-writer"])

class ContinuationReconciliationTests(unittest.TestCase):
    """Legacy switched orphan continuations settle without release effects."""
    from test_scheduler_broker import SchedulerBrokerTests as _base
    setUp=_base.setUp
    tearDown=_base.tearDown
    call=_base.call
    begin=_base.begin
    write=_base.write
    publish=_base.publish
    action=_base.action
    def fixture(self,switched=True):
        import hashlib
        item=self.begin("orphan-continue-task");self.write(item,"README.md","published\n");job,commit=self.publish(item)
        scheduler=self.broker.scheduler;store=scheduler.store
        with store.transaction()as db:store.update(db,store.get(item["key"],db),state="orphaned")
        value=store.get(item["key"]);owner=scheduler.owner(self.trusted,self.workspace)
        job["source_generation"]=value["generation"]
        item["base_inputs_sha256"]=self.broker.scheduler_digest((Path(item["workspace_path"]).parent/"baseline.tar").read_bytes())
        original={"action":"continue","task_id":item["task_id"],"request_id":"legacy-orphan-continue","expected_revision":value["revision"],"expected_epoch":value["epoch"]}
        path=scheduler.journal_path(owner,original["request_id"],item["key"])
        digest=hashlib.sha256(fixtures.host.scheduler_module.ownership.canonical([owner,original]).encode()).hexdigest()
        record={"digest":digest,"state":"pending","request_id":original["request_id"],"task_key":item["key"],"value":value,"previous_job":job["job_id"]}
        if switched:
            scheduler.write_record(path,record)
            with self.assertRaisesRegex(ValueError,"Editing ownership"):
                scheduler.continuation(item,original,value,record,path,owner,value["revision"],value["epoch"],"legacy-transition-token")
        request={"action":"reconcile_continuation","task_id":item["task_id"],"original_request_id":original["request_id"],"expected_transition_sha256":digest,"expected_revision":value["revision"],"expected_epoch":value["epoch"],"request_id":"recover-legacy-continuation"}
        return item,job,value,path,original,request
    def test_new_orphan_request_fails_before_journal_or_filesystem_changes(self):
        item,job,value,path,original,request=self.fixture(False)
        tree=Path(item["workspace_path"]).parent;before=self.broker.scheduler_task_snapshot(tree)
        with self.assertRaisesRegex(ValueError,"Recover editing ownership"):self.call("build_work",original)
        self.assertFalse(path.exists());self.assertFalse((self.broker.work_dir/"generations"/item["key"]).exists())
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),before)
    def test_reconcile_preserves_both_generations_and_original_release(self):
        item,job,value,path,original,request=self.fixture();tree=Path(item["workspace_path"]).parent
        before=self.broker.scheduler_task_snapshot(tree);archive=self.broker.work_dir/"generations"/item["key"]/job["job_id"]
        frozen=self.broker.scheduler_task_snapshot(archive);job_before=json.loads(json.dumps(job))
        result=self.call("build_work",request);v=result["ownership"]
        self.assertEqual((v["revision"],v["epoch"],v["generation"]),(value["revision"]+1,value["epoch"]+1,value["generation"]+1))
        self.assertEqual(v["scopes"],value["scopes"]);self.assertFalse(result["deployment_replayed"])
        self.assertEqual(self.broker.scheduler_task_snapshot(tree),before);self.assertEqual(self.broker.scheduler_task_snapshot(archive),frozen)
        self.assertEqual(job,job_before);self.assertEqual(item["status"],"open")
        self.assertEqual(self.call("build_work",request),result)
        self.assertEqual(self.call("build_work",original)["status"],"open")
        self.write(item,"README.md","authorized correction\n")
    def test_recovery_rejects_stale_binding_and_foreign_caller(self):
        item,job,value,path,original,request=self.fixture()
        with self.assertRaisesRegex(ValueError,"Stale"):self.call("build_work",{**request,"expected_revision":value["revision"]-1})
        with self.assertRaisesRegex(ValueError,"identity"):self.call("build_work",{**request,"expected_transition_sha256":"0"*64})
        with patch.dict(self.trusted,local_caller=False):
            with self.assertRaises((PermissionError,ValueError)):self.call("build_work",request)
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),value)
    def test_recovery_rejects_modified_correction_or_archive(self):
        item,job,value,path,original,request=self.fixture();tree=Path(item["workspace_path"])
        file=tree/"README.md";before=file.read_bytes();file.write_text("unreviewed correction\n")
        with self.assertRaisesRegex(ValueError,"source or archive"):self.call("build_work",request)
        file.write_bytes(before)
        archive=self.broker.work_dir/"generations"/item["key"]/job["job_id"]/"v3/README.md";archive.write_text("changed archive\n")
        with self.assertRaisesRegex(ValueError,"source or archive"):self.call("build_work",request)
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),value)
    def test_recovery_refuses_unresolved_execution(self):
        item,job,value,path,original,request=self.fixture()
        self.broker.jobs["uncertain-correction"]={"ownership_id":item["key"],"status":"uncertain"}
        with self.assertRaisesRegex(ValueError,"active execution"):self.call("build_work",request)
        self.assertEqual(self.broker.scheduler.store.get(item["key"]),value)
    def test_committed_mutation_with_failed_save_reconciles_once(self):
        item,job,value,path,original,request=self.fixture()
        with patch.object(self.broker,"_save_work",side_effect=OSError("lost save")):
            with self.assertRaises(OSError):self.call("build_work",request)
        committed=self.broker.scheduler.store.get(item["key"])
        result=self.call("build_work",request)
        self.assertEqual(result["ownership"],committed);self.assertEqual(self.broker.scheduler.store.get(item["key"]),committed)
        self.assertEqual(json.loads(path.read_text())["state"],"done")

class CompilerManifestRecoveryTests(unittest.TestCase):
    """Unhealthy API recovery reads immutable compiler evidence without mounting state."""
    def fixture(self,manifest="/build/src/main.rs\n/build/src/context/tool_output.rs\n"):
        self.calls=[];self.inspect_count=0
        self.identity={"Id":"a"*64,"Image":"sha256:"+"b"*64}
        def command(argv,timeout,private_raw):
            self.calls.append(argv)
            if argv[1]=="exec":raise RuntimeError("container restarting")
            return manifest
        self.runner=types.SimpleNamespace(command=command,inspect=lambda name:dict(self.identity))
    def test_fallback_preserves_exact_image_and_required_manifest(self):
        self.fixture()
        with patch.object(fixtures.host.subprocess,"run")as cleanup:
            result=fixtures.host.Runner.core_compile_inputs(self.runner)
        self.assertEqual(result,{"v3/src/main.rs","v3/src/context/tool_output.rs"})
        argv=self.calls[1];self.assertIn("--read-only",argv);self.assertNotIn("--mount",argv);self.assertNotIn("-v",argv)
        self.assertEqual(argv[argv.index("--network")+1],"none")
        self.assertEqual(argv[-2],self.identity["Image"]);self.assertEqual(argv[-1],"/usr/local/lib/webagent/core-inputs.txt")
        self.assertEqual(argv[argv.index("--entrypoint")+1],"/bin/cat");cleanup.assert_called_once()
    def test_changed_identity_or_missing_main_manifest_fails_closed(self):
        self.fixture("/build/config/example.json\n")
        with patch.object(fixtures.host.subprocess,"run"):
            with self.assertRaisesRegex(ValueError,"manifest unavailable"):fixtures.host.Runner.core_compile_inputs(self.runner)
        self.fixture()
        def inspect(name):
            self.inspect_count+=1
            return {**self.identity,"Id":("c"*64 if self.inspect_count>1 else self.identity["Id"])}
        self.runner.inspect=inspect
        with patch.object(fixtures.host.subprocess,"run"):
            with self.assertRaisesRegex(ValueError,"runtime changed"):fixtures.host.Runner.core_compile_inputs(self.runner)
    def test_available_live_manifest_uses_no_fallback(self):
        self.fixture();self.runner.command=lambda *a,**kw:"/build/src/main.rs\n"
        with patch.object(fixtures.host.subprocess,"run")as cleanup:
            self.assertEqual(fixtures.host.Runner.core_compile_inputs(self.runner),{"v3/src/main.rs"})
        cleanup.assert_not_called()

class UIFixtureEvidenceReuseTests(unittest.TestCase):
    def setUp(self):
        import types
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name)
        self.files={"v3/ui/a.js":(420,b"export const a=1;"),"v3/ui/a.test.mjs":(420,b"import './a.js';"),
            "v3/ui/b.test.mjs":(420,b"import fs from 'node:fs'; fs.readFileSync(variable);"),"v3/ui/unrelated.js":(420,b"const other=1;")}
        for path,(_,body)in self.files.items():
            target=self.root/path;target.parent.mkdir(parents=True,exist_ok=True);target.write_bytes(body)
        self.calls=[];self.job={"job_id":"first"}
        self.runner=types.SimpleNamespace(job_context=types.SimpleNamespace(job=self.job),
            index_command=lambda argv,**kwargs:self.calls.append(argv),ui_test_timeout=lambda tests,job=None:120)
        self.config={**fixtures.host.CONFIG,"scheduler":{**fixtures.host.CONFIG.get("scheduler",{}),"ui_test_image":"sha256:"+"1"*64}}
        state=patch.object(fixtures.host,"STATE",self.root/"state");state.start();self.addCleanup(state.stop)
    def run_tests(self,images=None):
        evidence=fixtures.host.ui_policy_module.dependencies(self.files,["v3/ui/a.js"])
        evidence["runtime_images"]=images or {"api":"sha256:"+"2"*64,"loop":"sha256:"+"3"*64}
        with patch.object(fixtures.host,"CONFIG",self.config):
            return fixtures.host.Runner.validate_selected_tests(self.runner,"fixture-job",self.root,evidence)
    def test_unrelated_rebase_reuses_resolved_fixture_and_executes_unknown(self):
        first=self.run_tests();self.job["ui_test_evidence"]=first
        self.files["v3/ui/unrelated.js"]=(420,b"const other=2;")
        second=self.run_tests()
        self.assertEqual(second["reused_tests"],["v3/ui/a.test.mjs"])
        self.assertEqual(second["executed_tests"],["v3/ui/b.test.mjs"])
        self.assertNotIn("/candidate/v3/ui/a.test.mjs",self.calls[-1])
        self.assertFalse(first["fixtures"]["v3/ui/a.test.mjs"]["reused"])
        self.assertEqual(second["fixtures"]["v3/ui/a.test.mjs"]["verified_at"],first["fixtures"]["v3/ui/a.test.mjs"]["verified_at"])
    def test_relevant_change_and_test_runtime_change_require_execution(self):
        first=self.run_tests();self.job["ui_test_evidence"]=first
        self.files["v3/ui/a.js"]=(420,b"export const a=2;")
        second=self.run_tests();self.assertIn("v3/ui/a.test.mjs",second["executed_tests"])
        self.files["v3/ui/a.js"]=(420,b"export const a=1;")
        self.config["scheduler"]["ui_test_image"]="sha256:"+"4"*64
        self.assertEqual(set(self.run_tests()["executed_tests"]),set(first["tests"]))
    def test_exact_bindings_reuse_without_frontend_admission(self):
        first=self.run_tests();self.job["ui_test_evidence"]=first;before=len(self.calls)
        second=self.run_tests();self.assertTrue(second["reused"]);self.assertEqual(len(self.calls),before)
    def test_failed_or_legacy_evidence_never_reuses(self):
        first=self.run_tests();self.job["ui_test_evidence"]={**first,"status":"failed"}
        import shutil;shutil.rmtree(self.root/"state/ui-test-evidence")  # judge the job's own evidence only
        self.assertFalse(self.run_tests()["reused"])
        self.job["ui_test_evidence"]={"status":"passed","binding":first["binding"]}
        shutil.rmtree(self.root/"state/ui-test-evidence")
        self.assertFalse(self.run_tests()["reused"])
    def test_execution_exception_records_no_new_success(self):
        first=self.run_tests();self.job["ui_test_evidence"]=first
        self.files["v3/ui/a.js"]=(420,b"changed")
        self.runner.index_command=lambda *a,**kw:(_ for _ in ()).throw(PermissionError("cancelled"))
        with self.assertRaises(PermissionError):self.run_tests()
        self.assertIs(self.job["ui_test_evidence"],first)

    def test_runtime_image_policy_and_fixture_changes_invalidate(self):
        first=self.run_tests();self.job["ui_test_evidence"]=first
        # Fixtures never mount or reach runtime images: a resolved fixture reuses its
        # cross-release record; the unresolved fixture still runs.
        changed=self.run_tests({"api":"sha256:"+"5"*64,"loop":"sha256:"+"3"*64})
        self.assertEqual((sorted(changed["reused_tests"]),changed["executed_tests"]),(["v3/ui/a.test.mjs","v3/ui/b.test.mjs"],[]))
        self.files["v3/ui/a.test.mjs"]=(420,b"import './a.js'; // new assertions")
        self.assertIn("v3/ui/a.test.mjs",self.run_tests()["executed_tests"])
        self.files["v3/ui/a.test.mjs"]=(420,b"import './a.js';")
        self.job["ui_test_evidence"]={**first,"fixtures":{p:{**row,"binding":"old recipe"}for p,row in first["fixtures"].items()}}
        # A real recipe change also changes every cross-release key; model it by dropping the old records.
        import shutil;shutil.rmtree(self.root/"state/ui-test-evidence")
        self.assertEqual(set(self.run_tests()["executed_tests"]),set(first["tests"]))

class InstalledUIPolicyPublicationTests(unittest.TestCase):
 def test_ui_policy_requires_exact_installed_bytes_and_operator(self):
  import types
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary)
   for name,body in [("host.py",b"installed host"),("ui_policy.py",b"installed policy")]:
    (root/name).write_bytes(body)
   broker=fixtures.host.Broker(root/"jobs",fixtures.FakeRunner())
   blob=fixtures.context(extra={"v3/build-service/host.py":"installed host","v3/build-service/ui_policy.py":"installed policy"})
   changed=["v3/build-service/ui_policy.py","v3/tests/test_ui_policy.py"]
   protected=types.SimpleNamespace(st_mode=0o100644,st_uid=0,st_nlink=1)
   with patch.object(fixtures.host,"CONFIG",{**fixtures.host.CONFIG,"service_dir":str(root)}),patch.object(fixtures.host.os,"fstat",return_value=protected):
    self.assertTrue(broker.host_source_only(changed,blob,{"local_caller":True}))
    self.assertFalse(broker.host_source_only(changed,blob,{}))
    (root/"ui_policy.py").write_bytes(b"different policy")
    self.assertFalse(broker.host_source_only(changed,blob,{"local_caller":True}))
   broker.shutdown()


class RetryFailedFirstSourceTests(unittest.TestCase):
 def test_the_previous_failed_release_of_the_task_supplies_the_first_tests(self):
  """R1 (12-20): names come from the task's newest earlier release, only when that release failed."""
  import threading,types
  def job(i,status,**extra):return {"job_id":"j%d"%i,"task_id":"t","operation":"build_deploy","status":status,"created_at":float(i),**extra}
  old=job(1,"failed",failing_tests=["m::tests::x","v3/web/a.test.mjs"],ui_test_failure={"files":["v3/ui/b.test.mjs"]})
  new=job(3,"running")
  broker=types.SimpleNamespace(lock=threading.Lock(),jobs={"j1":old,"j3":new},_save=lambda j:None)
  fixtures.host.Broker._retry_failed_first(broker,new)
  self.assertEqual(new["retry_failed_first"],{"from_job":"j1","rust":["m::tests::x"],"ui":["v3/ui/b.test.mjs","v3/web/a.test.mjs"]})
  # A later release of the task completed: the failure is resolved, nothing runs first.
  later=job(5,"running");broker.jobs.update(j2=job(2,"completed"),j5=later)
  fixtures.host.Broker._retry_failed_first(broker,later)
  self.assertNotIn("retry_failed_first",later)


class StepFaultRetryTests(unittest.TestCase):
 """12-20 (user approved 11:15): a broker or machine fault in a step after compile and tests repeats that step."""
 def broker(self):
  import threading,types
  saved=[]
  value=types.SimpleNamespace(lock=threading.Lock(),runner=types.SimpleNamespace(secrets=()),_save=saved.append)
  return value,saved
 def run_step(self,errors,job=None):
  h=fixtures.host;broker,saved=self.broker();job=job or {"job_id":"0"*36};calls=[]
  def work():
   calls.append(1)
   if errors:raise errors.pop(0)
   return "done"
  with patch.object(h,"STEP_FAULT_PAUSE_SECONDS",0):
   try:return h.Broker._repeat_step(broker,job,"preparing_plugins",work),calls,job
   except BaseException as error:return error,calls,job
 def test_a_passing_fault_repeats_only_the_step(self):
  fault=RuntimeError("Protected resource operation cpu failed: FileNotFoundError: [Errno 2] No such file or directory")
  result,calls,job=self.run_step([fault])
  self.assertEqual((result,len(calls)),("done",2));self.assertEqual([r["step"]for r in job["step_retries"]],["preparing_plugins"])
 def test_a_persisting_fault_fails_naming_the_step(self):
  result,calls,_=self.run_step([RuntimeError("failed to get session")for _ in range(5)])
  self.assertEqual(len(calls),fixtures.host.STEP_FAULT_ATTEMPTS)
  self.assertIsInstance(result,RuntimeError);self.assertIn("Release step preparing_plugins failed 3 times",str(result))
 def test_real_failures_cancellation_and_started_effects_are_never_repeated(self):
  for error,job in ((ValueError("Dependency archive checksum mismatch: x.crate"),None),
                    (PermissionError("cancelled"),None),
                    (RuntimeError("Protected resource operation cpu failed"),{"job_id":"0"*36,"effects_started":True})):
   with self.subTest(error=str(error)):
    result,calls,_=self.run_step([error],job)
    self.assertIs(result,error);self.assertEqual(len(calls),1)
 def test_only_steps_before_any_effect_repeat_and_the_api_build_does_not(self):
  source=Path(fixtures.host.__file__).read_text()
  for step in ("building_loop","preparing_plugins","rollback_export","checking_candidate_images","checking_runtime_mounts"):
   self.assertIn('_repeat_step(job, "%s"'%step if step in("building_loop","rollback_export")else '_repeat_step(job,"%s"'%step,source)
  for step in ("creating_candidates","stopping_loop","switching_ui","promoting_checkout"):
   self.assertNotIn('_repeat_step(job,"%s"'%step,source);self.assertNotIn('_repeat_step(job, "%s"'%step,source)


class IgnoredConfigKeyTests(unittest.TestCase):
 def test_unread_keys_are_listed_for_a_startup_warning_and_still_load(self):
  """Cleanup audit 12-20: accepted keys nothing reads (failure_grace_seconds is not what keeps failed claims)."""
  config=fixtures.host._config_module
  value={"gate_container":"x","api_container":"a","scheduler":{"failure_grace_seconds":60,"note_ttl_seconds":3600,"park_after_minutes":15}}
  self.assertEqual(config.ignored_keys(value),["gate_container","scheduler.failure_grace_seconds","scheduler.note_ttl_seconds"])
  self.assertEqual(config.ignored_keys({"scheduler":{"park_after_minutes":15}}),[])
  self.assertIn("ignored_keys(CONFIG)",(Path(fixtures.host.__file__)).read_text())
  # worker_control (its restart route went 12-20) stays a written default until the checkout no longer requires it.
  self.assertIn("worker_control",config.defaults())
  self.assertEqual(config.ignored_keys({"worker_control":"/x"}),[])
  # A broker install writes the config without them (top-level: not in defaults; scheduler: this list).
  lifecycle=Path(fixtures.host.__file__).with_name("lifecycle.py").read_text()
  self.assertIn("IGNORED_SCHEDULER_KEYS",lifecycle);self.assertIn(".before-drop-",lifecycle);self.assertIn("config_keys_dropped",lifecycle)


class BrokerReleaseRebaseTests(unittest.TestCase):
 """12-20 cf27852c: a broker release (installed host-only source) rebases onto a live release that moved meanwhile."""
 def attempt(self,operation,installed):
  h=fixtures.host
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);broker=h.Broker(root/"jobs",fixtures.FakeRunner())
   files={"v3/src/main.rs":"fn main(){}","v3/ui/panel.js":"old ui","v3/build-service/host.py":"old host"}
   base=fixtures.context(extra=files)
   proposal=fixtures.context(extra={**files,"v3/build-service/host.py":"new host"})
   live=fixtures.context(extra={**files,"v3/ui/panel.js":"other release ui"})
   job={"job_id":str(uuid.uuid4()),"operation":operation,"base_inputs_sha256":h.context_digest(base)[0],"inputs_sha256":h.context_digest(proposal)[0]}
   folder=broker.state/job["job_id"];folder.mkdir();(folder/"base.tar").write_bytes(base);(folder/"task.tar").write_bytes(proposal)
   seen=[]
   def host_source_only(changed,blob,trusted):seen.append((sorted(changed),trusted));return installed
   try:
    with patch.object(broker,"host_source_only",side_effect=host_source_only):
     result=broker._rebase_after_ui(job,proposal,live_blob=live)
    return h.release.entries(result,h.context_digest),seen
   finally:broker.shutdown()
 def test_an_installed_broker_release_keeps_its_bytes_and_takes_the_other_release(self):
  entries,seen=self.attempt("host_service_deploy",True)
  self.assertEqual(entries["v3/build-service/host.py"][1],b"new host");self.assertEqual(entries["v3/ui/panel.js"][1],b"other release ui")
  self.assertEqual(seen,[(["v3/build-service/host.py"],{"local_caller":True})])
 def test_uninstalled_broker_bytes_still_fail(self):
  for operation in ("host_service_deploy","plugin_deploy","ui_deploy"):
   with self.subTest(operation=operation),self.assertRaisesRegex(ValueError,"parallel UI release changed runtime inputs"):
    self.attempt(operation,False)
 def test_installed_broker_bytes_rebase_in_any_release_kind(self):
  # 12-21: group C's plugin_deploy (sent there by its docs page) failed on a page release that touched none of its files.
  for operation in ("plugin_deploy","ui_deploy"):
   with self.subTest(operation=operation):
    entries,seen=self.attempt(operation,True)
    self.assertEqual(entries["v3/build-service/host.py"][1],b"new host");self.assertEqual(entries["v3/ui/panel.js"][1],b"other release ui")


class ResumeAfterRebaseTests(unittest.TestCase):
 """#938: a release moved onto a newer one and then resumed met conflicts in files it never changed (job 75a91975)."""
 FILES={"v3/src/main.rs":"fn main(){}","v3/ui/panel.js":"old ui","v3/docs/other.md":"first"}
 def test_a_resumed_job_compares_with_the_release_its_candidate_was_made_on(self):
  h=fixtures.host
  with tempfile.TemporaryDirectory()as temporary:
   broker=h.Broker(Path(temporary)/"jobs",fixtures.FakeRunner())
   base=fixtures.context(extra=self.FILES);task=fixtures.context(extra={**self.FILES,"v3/ui/panel.js":"new ui"})
   live=fixtures.context(extra={**self.FILES,"v3/docs/other.md":"second"})
   newest=fixtures.context(extra={**self.FILES,"v3/docs/other.md":"third"})
   job={"job_id":str(uuid.uuid4()),"operation":"ui_deploy","base_inputs_sha256":h.context_digest(base)[0],"inputs_sha256":h.context_digest(task)[0]}
   folder=broker.state/job["job_id"];folder.mkdir()
   for name,blob in(("base.tar",base),("task.tar",task),("candidate.tar",task),("admitted_base.tar",base)):(folder/name).write_bytes(blob)
   try:
    self.assertEqual(broker._candidate_base(folder),base)  # not moved yet: the release it started from
    broker._rebase_after_ui(job,task,live_blob=live)
    self.assertEqual(broker._candidate_base(folder),live)
    self.assertEqual((folder/"admitted_base.tar").read_bytes(),base)
    candidate=(folder/"candidate.tar").read_bytes()
    with self.assertRaises(h.release.SourceConflict):h.release.candidate(base,candidate,newest,h.context_digest)
    merged,changed=h.release.candidate(broker._candidate_base(folder),candidate,newest,h.context_digest)
    self.assertEqual(sorted(changed),["v3/ui/panel.js"])
    entries=h.release.entries(merged,h.context_digest)
    self.assertEqual((entries["v3/ui/panel.js"][1],entries["v3/docs/other.md"][1]),(b"new ui",b"third"))
   finally:broker.shutdown()


class RuntimeDocumentationRebaseTests(unittest.TestCase):
 def attempt(self,live_extra,installed=None,built=None):
  h=fixtures.host
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);runner=fixtures.FakeRunner();broker=h.Broker(root/"jobs",runner)
   base=fixtures.context(extra={"v3/src/main.rs":"fn main(){}","v3/docs/note.md":"old note","v3/ui/panel.js":"old ui"})
   proposal=fixtures.context(extra={"v3/src/main.rs":"fn main(){}","v3/docs/note.md":"old note","v3/ui/panel.js":"old ui","v3/src/change.rs":"task change"})
   live_files={"v3/src/main.rs":"fn main(){}","v3/docs/note.md":"old note","v3/ui/panel.js":"old ui",**live_extra}
   live=fixtures.context(extra={n:v for n,v in live_files.items()if v is not None})
   job={"job_id":str(uuid.uuid4()),"base_inputs_sha256":h.context_digest(base)[0],"inputs_sha256":h.context_digest(proposal)[0],"linked_stable":{"compiled_inputs":built if built is not None else {"v3/src/main.rs":"hash"}}}
   folder=broker.state/job["job_id"];folder.mkdir();(folder/"base.tar").write_bytes(base);(folder/"task.tar").write_bytes(proposal)
   runner.core_compile_inputs=lambda: installed if installed is not None else {"v3/src/main.rs"}
   try:
    result=broker._rebase_after_ui(job,proposal,tested_runtime=True,live_blob=live)
    return h.release.entries(result,h.context_digest),job
   finally:broker.shutdown()
 def test_notes_and_ui_survive_rebase_with_both_compiler_attestations(self):
  entries,job=self.attempt({"v3/docs/note.md":"new note","v3/ui/panel.js":"new ui"})
  self.assertEqual(entries["v3/docs/note.md"][1],b"new note");self.assertEqual(entries["v3/ui/panel.js"][1],b"new ui");self.assertIn("v3/src/change.rs",entries);self.assertIn("built_inputs_sha256",job)
 def test_embedded_note_or_missing_attestation_is_rejected(self):
  for installed,built in [({"v3/src/main.rs","v3/docs/note.md"},{"v3/src/main.rs":"hash"}),({"v3/src/main.rs"},{"v3/src/main.rs":"hash","v3/docs/note.md":"hash"}),(set(),{"v3/src/main.rs":"hash"}),({"v3/src/main.rs"},{})]:
   with self.subTest(installed=installed,built=built),self.assertRaisesRegex(ValueError,"runtime build inputs"):
    self.attempt({"v3/docs/note.md":"new note"},installed,built)
 def test_runtime_change_is_rejected_even_with_notes(self):
  with self.assertRaisesRegex(ValueError,"runtime build inputs|Compiler-attested"):
   self.attempt({"v3/docs/note.md":"new note","v3/src/main.rs":"fn main(){panic!()}"} )
 def test_rename_and_deletion_of_unembedded_notes_are_safe(self):
  entries,_=self.attempt({"v3/docs/note.md":None,"v3/docs/new.md":"renamed note"})
  self.assertIn("v3/docs/new.md",entries);self.assertNotIn("v3/docs/note.md",entries)


class InputDriftFailFastTests(unittest.TestCase):
 """Prove the deferred rebase is re-attested before compilation instead of after the suite."""
 def attest(self,live_extra,job_extra=None):
  h=fixtures.host
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);runner=fixtures.FakeRunner();broker=h.Broker(root/"jobs",runner)
   base=fixtures.context(extra={"v3/src/main.rs":"fn main(){}","v3/ui/panel.js":"old ui"})
   proposal=fixtures.context(extra={"v3/src/main.rs":"fn main(){}","v3/ui/panel.js":"old ui","v3/src/change.rs":"task change"})
   live_files={"v3/src/main.rs":"fn main(){}","v3/ui/panel.js":"old ui",**live_extra}
   live=fixtures.context(extra={n:v for n,v in live_files.items()if v is not None})
   job={"job_id":str(uuid.uuid4()),"operation":"build_deploy","isolated":True,"base_inputs_sha256":h.context_digest(base)[0],"inputs_sha256":h.context_digest(proposal)[0]}
   job.update(job_extra or {})
   folder=broker.state/job["job_id"];folder.mkdir();(folder/"base.tar").write_bytes(base);(folder/"task.tar").write_bytes(proposal)
   runner.core_compile_inputs=lambda:{"v3/src/main.rs"}
   try:
    with patch.object(broker,"_current_release_blob",return_value=live):return broker.attest_release_base(job,proposal)
   finally:broker.shutdown()
 def test_concurrent_runtime_change_fails_with_the_publication_class(self):
  with self.assertRaisesRegex(ValueError,"runtime build inputs changed during UI release"):
   self.attest({"v3/src/main.rs":"fn main(){panic!()}"})
 def test_concurrent_hot_and_note_changes_stay_rebasable(self):
  self.attest({"v3/ui/panel.js":"new ui","v3/docs/note.md":"new note"})
 def test_unchanged_live_base_and_non_publication_jobs_are_skipped(self):
  self.attest({})
  self.attest({"v3/src/main.rs":"fn main(){panic!()}"},{"operation":"build"})
  self.attest({"v3/src/main.rs":"fn main(){panic!()}"},{"prepared_publication":True})
 def test_attestation_leaves_the_job_and_its_state_folder_untouched(self):
  h=fixtures.host
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);runner=fixtures.FakeRunner();broker=h.Broker(root/"jobs",runner)
   base=fixtures.context(extra={"v3/src/main.rs":"fn main(){}"})
   proposal=fixtures.context(extra={"v3/src/main.rs":"fn main(){}","v3/src/change.rs":"task change"})
   live=fixtures.context(extra={"v3/src/main.rs":"fn main(){}","v3/ui/panel.js":"new ui"})
   job={"job_id":str(uuid.uuid4()),"operation":"build_deploy","isolated":True,"base_inputs_sha256":h.context_digest(base)[0],"inputs_sha256":h.context_digest(proposal)[0]}
   folder=broker.state/job["job_id"];folder.mkdir();(folder/"base.tar").write_bytes(base);(folder/"task.tar").write_bytes(proposal)
   runner.core_compile_inputs=lambda:{"v3/src/main.rs"}
   snapshot=dict(job)
   try:
    with patch.object(broker,"_current_release_blob",return_value=live):broker.attest_release_base(job,proposal)
   finally:broker.shutdown()
   self.assertEqual(job,snapshot);self.assertEqual(sorted(p.name for p in folder.iterdir()),["base.tar","task.tar"])


class FailureFieldTests(unittest.TestCase):
 """P2: a receipt names its kind, failing tests and the real cause line."""
 def fields(self,text,error=None):
  h=fixtures.host
  return h.failure_fields(error if error is not None else ValueError(text))
 def test_stack_overflow_is_a_test_failure_with_the_cause_line(self):
  fields=self.fields("fixed command failed: \nrunning 853 tests\ntest actions::x::y ... ok\nthread 'actions::x::z' has overflowed its stack\nfatal runtime error: stack overflow, aborting\n")
  self.assertEqual(fields["failure_kind"],"test")
  self.assertIn("overflowed its stack",fields["failure_line"])
 def test_failing_tests_are_named_from_libtest_output(self):
  fields=self.fields("fixed command failed: \ntest alpha ... FAILED\ntest beta ... ok\nfailures:\n    gamma::delta\n    epsilon\n\n")
  self.assertEqual(fields["failure_kind"],"test")
  self.assertEqual(fields["failing_tests"],["gamma::delta","epsilon"])
 def test_failing_tests_are_named_from_node_test_output(self):
  fields=self.fields("fixed command failed: \n    at Test.runInAsyncScope (node:async_hooks:211:14)\n\u2716 failing tests:\n\n"
                     "test at /candidate/v3/web/chat/transcript/transcript.test.mjs:60:1\n"
                     "\u2716 a panel sits by its stored position (3.1ms)\n  AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:\n")
  self.assertEqual(fields["failure_kind"],"test")
  self.assertEqual(fields["failing_tests"],["a panel sits by its stored position (web/chat/transcript/transcript.test.mjs:60)"])
  self.assertEqual(fields["failure_line"],"AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:")
 def test_the_cause_line_is_the_first_diagnostic_not_cargos_summary(self):
  clippy=("fixed command failed: \nsrc/a.rs:3:5: warning: unused `axum::Json` that must be used\n"
          "error: this loop never actually loops\n  --> src/b.rs:9:5\nwarning: `webagent-v3` generated 1 warning\n"
          "error: could not compile `webagent-v3` (bin \"webagent-v3\" test) due to 1 previous error\n")
  self.assertEqual(self.fields(clippy)["failure_line"],"error: this loop never actually loops")
  self.assertEqual(self.fields(clippy)["failure_kind"],"compile")
  typed="error[E0308]: mismatched types\nerror: aborting due to 1 previous error\nerror: could not compile `x`\n"
  self.assertEqual(self.fields(typed)["failure_line"],"error[E0308]: mismatched types")
  self.assertEqual(self.fields("error: could not compile `x` due to previous error")["failure_line"],"error: could not compile `x` due to previous error")
 def test_the_first_diagnostic_survives_a_trimmed_log(self):
  first=fixtures.host.first_diagnostic
  head=b"warning: unused\nerror: this loop never actually loops\n  --> src/b.rs:9:5\n"
  self.assertEqual(first(head),"error: this loop never actually loops")
  self.assertEqual(first(b"error[E0308]: mismatched types\n"),"error[E0308]: mismatched types")
  self.assertIsNone(first(b"warning: x\nerror: could not compile `x`\nerror: aborting due to 1 previous error\n"))
  short=("src/a.rs:3:5: warning: unused `axum::Json` that must be used\n"
         "src/b.rs:9:5: error: this loop never actually loops\n"
         "error: could not compile `webagent-v3` (bin \"webagent-v3\" test) due to 1 previous error\n")
  self.assertEqual(first(short.encode()),"src/b.rs:9:5: error: this loop never actually loops")
  self.assertEqual(self.fields("fixed command failed: "+short)["failure_line"],"src/b.rs:9:5: error: this loop never actually loops")
 def test_compile_drift_and_authority_kinds(self):
  self.assertEqual(self.fields("error[E0432]: unresolved import `x`")["failure_kind"],"compile")
  self.assertEqual(self.fields("error: could not compile `webagent-v3` due to previous error")["failure_kind"],"compile")
  self.assertEqual(self.fields("runtime build inputs changed during UI release")["failure_kind"],"input-drift")
  self.assertEqual(self.fields("Compilation changed application inputs")["failure_kind"],"input-drift")
  self.assertEqual(fixtures.host.failure_fields(PermissionError("Installed host source changed after admission"))["failure_kind"],"authority")
  self.assertEqual(self.fields("Sealed engine descriptor changed")["failure_kind"],"contract")
  # A bare raised error with no recognised marker names its type and the frame that raised it.
  try:raise RuntimeError("bad parameter or other API misuse")
  except RuntimeError as error:raised=error
  line=fixtures.host.failure_fields(raised)["failure_line"]
  self.assertTrue(line.startswith("RuntimeError at test_build_service.py:"),line);self.assertIn("API misuse",line)
 def test_fd_loaded_installed_host_keeps_the_broker_module_frame(self):
  # The installed broker runs host.py as /proc/self/fd/<n> (bootstrap.py _drop_and_exec): its frames have no .py name.
  h=fixtures.host;namespace={"executor":h.executor_module}
  try:exec(compile("def check():\n    executor.check_profile('bad')\ncheck()\n","/proc/self/fd/11","exec"),namespace)
  except ValueError as error:raised=error
  with patch.object(h,"__file__","/proc/self/fd/11"):fields=h.failure_fields(raised)
  self.assertEqual(fields["failure_kind"],"contract")
  self.assertRegex(fields["failure_line"],r"^ValueError at executor\.py:\d+ in check_profile: Unsupported compile-check feature profile$")
 def test_fd_loaded_installed_host_names_its_own_frame_host_py(self):
  h=fixtures.host
  text="clippy findings in this task's changed Rust files:\nsrc/a.rs:1:1: warning: unused variable: `x`"
  try:exec(compile("raise ValueError(%r)\n"%text,"/proc/self/fd/11","exec"),{})
  except ValueError as error:raised=error
  with patch.object(h,"__file__","/proc/self/fd/11"):fields=h.failure_fields(raised)
  self.assertEqual(fields["failure_kind"],"contract")
  self.assertIn(text,fields["failure_line"])
  self.assertTrue(fields["failure_line"].startswith("ValueError at host.py:"),fields["failure_line"])
  self.assertTrue(h.BROKER_FAILURE_WHERE.match(fields["failure_line"]),fields["failure_line"])
 def test_job_view_leads_with_failing_tests(self):
  broker=fixtures.host.Broker.__new__(fixtures.host.Broker)
  broker.runner=type("R",(),{"secrets":()})();broker.jobs={}
  broker._queue_preflight=lambda *a:None
  job={"job_id":"j1","status":"failed","phase":"finished","reason":"warning: x\n"+"test a ... ok\n"*400,
       "failure_kind":"test","failing_tests":["m::t1","m::t2"],"failure_line":"thread 'm::t1' panicked at src/x.rs:1:1:"}
  view=broker._view(job)
  self.assertEqual(view["failing_tests"],["m::t1","m::t2"])
  self.assertTrue(view["reason"].startswith("failing tests: m::t1, m::t2. thread 'm::t1' panicked at src/x.rs:1:1:"))
 def test_job_view_leads_with_the_compile_error_line_when_no_test_failed(self):
  broker=fixtures.host.Broker.__new__(fixtures.host.Broker)
  broker.runner=type("R",(),{"secrets":()})();broker.jobs={}
  broker._queue_preflight=lambda *a:None
  error="error[E0599]: no method named `account_by_id` found for struct `Store`"
  job={"job_id":"j2","status":"failed","phase":"finished","reason":"warning: unused import\n"*40+error+"\n",
       "failure_kind":"compile","failure_line":error}
  view=broker._view(job)
  self.assertNotIn("failing_tests",view)
  self.assertTrue(view["reason"].startswith("error: "+error+"\nwarning: unused import"))
 def test_fields_stay_bounded(self):
  self.assertLessEqual(len(self.fields("panicked at 'x'\n"+"A"*600)["failure_line"]),4000)
  asserts=self.fields("thread 'x' panicked at src/a.rs:1:1:\nassertion `left == right` failed\n  left: 1\n right: 2\nnote: run with RUST_BACKTRACE=1\n")
  self.assertIn("left: 1",asserts["failure_line"]);self.assertIn("right: 2",asserts["failure_line"])
  fields=self.fields("failures:\n"+"".join("    name-%d\n"%i for i in range(7)))
  self.assertLessEqual(len(fields["failing_tests"]),20)


class HostPhaseTimingTests(unittest.TestCase):
 """P3: host-side publication and packaging work appears in phase_timings."""
 def test_completed_and_failed_outcomes_are_recorded(self):
  h=fixtures.host;job={}
  with h.host_phase(job,"rollback_export"):pass
  with self.assertRaises(ValueError):
   with h.host_phase(job,"recreate_api"):raise ValueError("stop")
  self.assertEqual([t["phase"] for t in job["phase_timings"]],["rollback_export","recreate_api"])
  self.assertEqual([t["outcome"] for t in job["phase_timings"]],["completed","failed"])
  self.assertTrue(all(t["recipe"].startswith("host:v1:") and t["seconds"]>=0 for t in job["phase_timings"]))
 def test_phase_timings_stay_bounded(self):
  h=fixtures.host;job={"phase_timings":[{"phase":"x"} for _ in range(200)]}
  with h.host_phase(job,"checking_ui"):pass
  self.assertLessEqual(len(job["phase_timings"]),128)
  self.assertEqual(job["phase_timings"][-1]["phase"],"checking_ui")


class EngineModulePathTests(unittest.TestCase):
 def test_native_schema_keeps_asset_publication_after_move(self):
  self.assertTrue(fixtures.host.hot_source_path("v3/src/engine/tools/administrator-schemas.json"))
  self.assertTrue(fixtures.host.hot_source_path("v3/config/administration/native-tools.json"))
  self.assertFalse(fixtures.host.hot_source_path("v3/src/engine/loop/run.rs"))
  self.assertFalse(fixtures.host.hot_source_path("v3/src/engine/tools/dispatch.rs"))
  # The new web/ UI publishes without a compile, like ui/.
  self.assertTrue(fixtures.host.hot_source_path("v3/web/chat/a.js"))
  # Downloadable tools under tools/ (the harness bridge client) publish the same way.
  self.assertTrue(fixtures.host.hot_source_path("v3/tools/harness-bridge/harness-bridge.py"))
  self.assertFalse(fixtures.host.hot_source_path("v3/toolset/a.py"))
  # The product's name and logos (docs/branding.md) publish the same way.
  self.assertTrue(fixtures.host.hot_source_path("v3/brand/logo.svg"))
  self.assertFalse(fixtures.host.hot_source_path("v3/brands/logo.svg"))

class ExternalDefaultRoutingTests(unittest.TestCase):
 """Real isolated finish classification requires installed compiler evidence for external defaults."""
 def setUp(self):
  fixtures.BuildTests.setUp(self)
  # Live admission enforces ownership, which runs Scheduler.components on every apply and finish (12-23: in observe
  # these tests could not see that it read the installed manifest and refused the finish when it was unreadable).
  self.broker.scheduler.mode="enforce"
 tearDown=fixtures.BuildTests.tearDown
 call=fixtures.BuildTests.call
 wait=fixtures.BuildTests.wait
 def route_default(self,name,evidence):
  if getattr(self,"_route_started",False):self.tearDown();self.setUp()
  self._route_started=True
  if evidence is False:self.runner.core_compile_inputs=lambda:(_ for _ in()).throw(ValueError("manifest unavailable"))
  else:self.runner.core_compile_inputs=lambda:evidence
  task=self.call("v3_build_work",{"action":"begin","task_id":"external-default-"+uuid.uuid4().hex,"summary":"External default fixture","mode":"isolated"})
  path=Path(task["workspace_path"])/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text("{}")
  digest=self.call("v3_build_work",{"action":"status","task_id":task["task_id"]})["own"][0]["workspace_inputs_sha256"]
  result=self.call("v3_build_work",{"action":"finish","task_id":task["task_id"],"expected_inputs_sha256":digest})
  return self.wait(result)["operation"]
 def test_defaults_publish_only_when_current_compiler_excludes_them(self):
  for name in ("config/prompts.json","config/tool-output-retention.json","config/administration/native-tools.json"):
   with self.subTest(name=name):
    self.assertEqual(self.route_default(name,{"v3/src/main.rs"}),"plugin_deploy")
    self.assertEqual(self.route_default(name,{"v3/src/main.rs","v3/"+name}),"build_deploy")
 def test_unavailable_or_unrecognized_evidence_never_grants_default_publication(self):
  for name in ("config/prompts.json","config/administration/native-tools.json"):
   for evidence in (False,set(),{"v3/docs/note.md"}):
    with self.subTest(name=name,evidence=evidence):
     self.assertEqual(self.route_default(name,evidence),"build_deploy")

class LiveFileRoutingTests(unittest.TestCase):
 """A task that changes only live files takes the fast lane; with code it takes the full release."""
 setUp=fixtures.BuildTests.setUp
 tearDown=fixtures.BuildTests.tearDown
 call=fixtures.BuildTests.call
 def plan(self,files,evidence={"v3/src/main.rs"}):
  if getattr(self,"_started",False):self.tearDown();self.setUp()
  self._started=True
  manifest=json.dumps({"version":1,"files":["crates/modules/context/*.json","crates/modules/context/prompts/*.md"]})
  self.runner.blob=fixtures.context(extra={"v3/live-files.json":manifest,"v3/crates/modules/context/policy.json":"{}",
      "v3/crates/modules/context/prompts/summary.md":"old","v3/crates/modules/context/src/lib.rs":"code"})
  if evidence is False:self.runner.core_compile_inputs=lambda:(_ for _ in()).throw(ValueError("manifest unavailable"))
  else:self.runner.core_compile_inputs=lambda:evidence
  task=self.call("v3_build_work",{"action":"begin","task_id":"live-route-"+uuid.uuid4().hex,"summary":"Live file fixture","mode":"isolated"})
  for name,body in files.items():
   Path(task["workspace_path"],name).parent.mkdir(parents=True,exist_ok=True);Path(task["workspace_path"],name).write_text(body)
  return self.call("v3_build_work",{"action":"preflight","task_id":task["task_id"]})["release_plan"]
 def test_live_only_change_publishes_without_core_build(self):
  plan=self.plan({"crates/modules/context/policy.json":'{"a":1}',"crates/modules/context/prompts/summary.md":"new"})
  self.assertEqual(plan["operation"],"plugin_deploy");self.assertIsNone(plan["refusal"])
 def test_code_compiler_read_or_unknown_evidence_takes_full_release(self):
  self.assertEqual(self.plan({"crates/modules/context/policy.json":'{"a":1}',"crates/modules/context/src/lib.rs":"changed"})["operation"],"build_deploy")
  self.assertEqual(self.plan({"crates/modules/context/policy.json":'{"a":1}'},{"v3/src/main.rs","v3/crates/modules/context/policy.json"})["operation"],"build_deploy")
  for evidence in (False,set()):
   with self.subTest(evidence=evidence):self.assertEqual(self.plan({"crates/modules/context/policy.json":'{"a":1}'},evidence)["operation"],"build_deploy")
 def test_task_starts_from_checkout_live_bytes_so_edits_after_in_place_saves_do_not_conflict(self):
  manifest=json.dumps({"version":1,"files":["crates/modules/context/*.json"]})
  files={"v3/live-files.json":manifest,"v3/crates/modules/context/src/lib.rs":"code"}
  released=fixtures.context(extra={**files,"v3/crates/modules/context/policy.json":'{"saved":0}'})
  self.runner.blob=fixtures.context(extra={**files,"v3/crates/modules/context/policy.json":'{"saved":1}'})
  self.runner.core_compile_inputs=lambda:{"v3/src/main.rs"}
  with patch.object(self.broker,"_current_release_blob",return_value=released):
   task=self.call("v3_build_work",{"action":"begin","task_id":"live-seed-"+uuid.uuid4().hex,"summary":"Live seed fixture","mode":"isolated"})
   path=Path(task["workspace_path"],"crates/modules/context/policy.json")
   self.assertEqual(path.read_text(),'{"saved":1}')
   path.write_text('{"saved":2}')
   result=self.call("v3_build_work",{"action":"preflight","task_id":task["task_id"]})
  self.assertEqual(result["release_plan"]["operation"],"plugin_deploy")
  self.assertEqual(result["synchronization"]["promotion_conflicts"],0)
 def test_credential_shaped_change_is_refused_by_path_only(self):
  token="ghp_"+"A"*24
  plan=self.plan({"crates/modules/context/prompts/summary.md":"token = "+token})
  self.assertIn("Possible credentials in changed files: crates/modules/context/prompts/summary.md line 1 (API key or token)",plan["refusal"])
  self.assertNotIn(token,json.dumps(plan))
  self.assertIsNone(self.plan({"crates/modules/context/prompts/summary.md":"new"})["refusal"])
 def test_broker_credential_scanner_matches_the_shared_samples(self):
  # The app's Rust guard (crates/modules/worker/src/git/guard.rs) checks the same samples.
  samples=[(b"plain text",False),(b"-----BEGIN "+b"PRIVATE KEY-----",True),(b"token = ghp_"+b"A"*24,True),
           (b"https://user:"+b"hunter2abc@host.example",True),(b"https://u:p@example.test",False),
           (b'password = "fixture-password"',False),(b'api_key = "'+b"AbCdEfGh123456"+b'"',True),
           (b"let secret_name = value();",False),(b"sk-1234567890abcdef",False),(b"AKIA"+b"B"*16,True),(b"sk-"+b"x"*20,True),
           (b"| [ta"+b"sk"+b"-progress-and-closeout-notes](x.md) |",False),(b"[a"+b"sk"+b"-mode-approval-prompt](a.md)",False),(b"ta"+b"sk"+b"-status-without-verification",False),(b"use sk-"+b"x"*20,True)]
  for sample,expected in samples:
   with self.subTest(sample=sample[:12]):self.assertEqual(fixtures.host.release.possible_credentials(sample),expected)
 def test_unparseable_live_json_is_refused(self):
  self.assertIn("Live JSON file does not parse: crates/modules/context/policy.json",self.plan({"crates/modules/context/policy.json":"{"})["refusal"])
 def test_invalid_ability_files_are_refused_by_name(self):
  refusal=self.plan({"abilities/Core/demo/skills/extra.skill.md":"no front matter\n"})["refusal"]
  self.assertEqual(refusal,"Ability file is invalid: abilities/Core/demo/skills/extra.skill.md: front matter missing: the file must start with a line containing only ---")
  good="---\nid: extra\ntitle: Extra\nwhen_to_use: Use it.\ndefault_mode: on_request\n---\nBody.\n"
  self.assertIsNone(self.plan({"abilities/Core/demo/skills/extra.skill.md":good})["refusal"])

class MoreTimeTests(unittest.TestCase):
 """A run that still reports progress at its time limit goes on once (scheduler.check_reactions more_time_percent)."""
 def run_command(self,script,percent=50,timeout=2,quiet=1.5,times=1,observed=True,**job):
  host=fixtures.host;runner=host.Runner.__new__(host.Runner);runner.cancel=fixtures.host.threading.Event();runner.secrets=[];runner.source="/"
  job={"job_id":"1"*8+"-1111-4111-8111-"+"1"*12,"operation":"check","check_task":"test","lease_until":0,**job}
  runner.job_context=types.SimpleNamespace(job=job,event=None,observation_scope={"phase":"test","recipe":"r","kind":"test","target":"t"}if observed else None,long_run=not observed)
  config={**host.CONFIG,"scheduler":{**host.CONFIG.get("scheduler",{}),"check_reactions":{"more_time_percent":percent},"time_limits":{"quiet_seconds":quiet,"more_time_times":times}}}
  with patch.object(host,"CONFIG",config),patch.object(host,"CommandObservation",MagicMock()):
   try:return job,runner.command(["sh","-c",script],timeout=timeout)
   except TimeoutError as error:return job,error
 def test_progress_at_the_limit_earns_one_extension(self):
  job,result=self.run_command("for i in 1 2 3 4 5;do echo $i;sleep .5;done",percent=100)
  self.assertEqual("1\n2\n3\n4\n5\n",result);self.assertEqual((2,2),(job["more_time"]["seconds"],job["more_time"]["after_seconds"]))
  self.assertGreater(job["lease_until"],0)
  job,result=self.run_command("while :;do echo x;sleep .2;done",timeout=1)  # once only
  self.assertIsInstance(result,TimeoutError);self.assertIn("after 2s",str(result));self.assertEqual(1,job["more_time"]["seconds"])
 def test_the_number_of_extensions_and_a_builds_own_values_count(self):
  loop="while :;do echo x;sleep .2;done"
  job,result=self.run_command(loop,percent=100,timeout=1,times=2)
  self.assertIn("after 3s",str(result));self.assertEqual((2,2,1),tuple(job["more_time"][k]for k in("seconds","times","after_seconds")))
  self.assertTrue(result.progressing)
  job,result=self.run_command(loop,percent=0,timeout=1,build_settings={"more_time_percent":100,"more_time_times":1})
  self.assertIn("after 2s",str(result))
  job,result=self.run_command("echo x;exec sleep 9",timeout=1,quiet=.4,build_settings={"quiet_seconds":60})
  self.assertEqual(1,job["more_time"]["times"])
 def test_a_run_on_the_sidekick_earns_more_time_too_and_the_sidekick_is_told_the_longest(self):
  job,result=self.run_command("for i in 1 2 3;do echo $i;sleep .5;done",percent=100,timeout=1,observed=False)
  self.assertEqual("1\n2\n3\n",result);self.assertEqual(1,job["more_time"]["seconds"])
  host=fixtures.host;runner=host.Runner.__new__(host.Runner);job={"operation":"check","build_settings":{"more_time_percent":50,"more_time_times":2}}
  self.assertEqual(1200,runner.longest_time(job,600))
  job["more_time"]={"seconds":300,"times":1};self.assertEqual(900,runner.longest_time(job,600))
  self.assertEqual(600,runner.longest_time({"operation":"build_deploy","phase":"testing"},600))
 def test_a_control_command_that_never_answers_is_not_a_run_still_at_work(self):
  host=fixtures.host;runner=host.Runner.__new__(host.Runner);runner.cancel=host.threading.Event();runner.secrets=[];runner.source="/"
  runner.job_context=types.SimpleNamespace(job={"job_id":"1"*36,"operation":"check","check_task":"ui_test"},event=None,observation_scope=None)
  with self.assertRaises(TimeoutError)as ended:runner.command(["sh","-c","exec sleep 9"],timeout=.5,private_raw=True)
  self.assertFalse(ended.exception.progressing)
 def test_a_silent_run_a_release_compile_and_the_setting_off_stop_at_the_limit(self):
  for script,percent,extra in(("echo x;exec sleep 9",50,{}),("while :;do echo x;sleep .2;done",0,{}),("while :;do echo x;sleep .2;done",50,{"operation":"build_deploy","phase":"testing"})):
   job,result=self.run_command(script,percent,1,.5,**extra)
   self.assertIsInstance(result,TimeoutError);self.assertNotIn("more_time",job)

class CommandObservationTests(unittest.TestCase):
 def test_stream_redaction_all_byte_boundaries(self):
  host=fixtures.host
  value='synthetic-'+'credential-value'
  text=('hello π🙂\n'+'author'+'ization: Bear'+'er '+value+'\n'+'pass'+'word='+value+'\n'+'ending '+value).encode()
  for split in range(len(text)+1):
   out=[];parser=host.CommandOutput([value],out.append)
   parser.feed(text[:split]);parser.feed(text[split:]);parser.feed(final=True)
   result=''.join(out)
   self.assertNotIn(value,result);self.assertIn('π🙂',result)
  out=[];parser=host.CommandOutput([value],out.append)
  for byte in text:parser.feed(bytes([byte]))
  parser.feed(final=True);self.assertNotIn(value,''.join(out))

 def test_multiline_and_overlong_records_never_publish_partial_values(self):
  host=fixtures.host;out=[];value='first-fragment\n'+'second-fragment'
  parser=host.CommandOutput([value],out.append)
  for data in [b'first-frag',b'ment\nsecond-',b'fragment\n']:
   parser.feed(data)
  self.assertNotIn('first-fragment',''.join(out));self.assertNotIn('second-fragment',''.join(out))
  out.clear();parser=host.CommandOutput([],out.append)
  parser.feed(('x'*20000+'author'+'ization:\n').encode());parser.feed(b'fixture-hidden\n')
  self.assertNotIn('fixture-hidden',''.join(out));self.assertLessEqual(len(parser.pending),parser.limit)
  out.clear();parser=host.CommandOutput([],out.append)
  parser.feed(('author'+'ization:\n').encode());parser.feed(b'fixture-hidden\n')
  self.assertNotIn('fixture-hidden',''.join(out))

 def test_url_passwords_and_private_key_blocks_are_masked(self):
  # Synthetic values assembled at run time, so no credential-shaped literal is committed.
  host=fixtures.host;pw='fixture'+'-pass'+'-value';body='QUJD'+'REVG'*12
  begin='-----BEGIN '+'OPENSSH PRIVATE'+' KEY-----';end='-----END '+'OPENSSH PRIVATE'+' KEY-----'
  url='https://'+'builder:'+pw+'@'+'example.test/repo.git'
  self.assertEqual(host.scrub('fetch '+url),'fetch https://'+'builder:'+'[redacted]'+'@example.test/repo.git')
  block=begin+'\n'+body+'\n'+body+'\n'+end+'\n'
  text=host.scrub('before\n'+block+'after\n')
  self.assertEqual(text,'before\n[redacted private key]\nafter\n')
  # Cut by an excerpt: no footer, or no header.
  self.assertNotIn(body,host.scrub('tail of log\n'+begin+'\n'+body+'\n'+body[:9]))
  cut=host.scrub(body[7:]+'\n'+body+'\n'+end+'\nnext line\n')
  self.assertNotIn(body[7:],cut);self.assertIn('next line',cut)
  # Streamed in any chunking, the block never reaches the log.
  data=('ok\n'+block+'url '+url+'\ndone\n').encode()
  for split in range(0,len(data)+1,7):
   out=[];parser=host.CommandOutput([],out.append)
   parser.feed(data[:split]);parser.feed(data[split:]);parser.feed(final=True)
   result=''.join(out)
   self.assertNotIn(body[:12],result);self.assertNotIn(pw,result)
   self.assertIn('ok\n',result);self.assertIn('done\n',result)
  pgp='-----BEGIN '+'PGP PRIVATE KEY'+' BLOCK-----\n'+body+'\n-----END '+'PGP PRIVATE KEY'+' BLOCK-----\n'
  self.assertEqual(host.scrub(pgp),'[redacted private key]\n')
  tok='ghp'+'_fixture'+'TokenValue'
  self.assertEqual(host.scrub('clone https://'+tok+'@example.test/r.git'),'clone https://'+'[redacted]'+'@example.test/r.git')
  # Ordinary text and URLs without credentials stay as they are.
  slash='abC1'+'/xyz'+'Q9'
  self.assertEqual(host.scrub('get https://'+'u:'+slash+'@example.test/r'),'get https://'+'u:'+'[redacted]'+'@example.test/r')
  for kept in ['http://'+'[::1]:8081/'+'@x','https://'+'example.test:8081/path/'+'@name','ssh://'+'git@example.test/r.git','https://'+'example.test/a?x=1&b=@c']:
   self.assertEqual(host.scrub(kept),kept)
  plain='see https://'+'example.test:8443/a'+'@b and git@example.test:org/repo and user@example.test ok'
  self.assertEqual(host.scrub(plain),plain)
  self.assertEqual(host.scrub('BEGIN and END of a test, base64 QUJD'),'BEGIN and END of a test, base64 QUJD')

 def test_failed_check_excerpt_keeps_the_first_compiler_error(self):
  # 12-22: check f7d14f94's compiler error was beyond the last 8,000 characters of its log.
  cut=fixtures.host.executor_module.failure_log_excerpt
  error='error[E0716]: temporary value dropped while borrowed\n  --> src/x.rs:3:9\n'
  log='Compiling a\n'+error+'\n'+'warning: unused\n'*2000+'error: could not compile `w`\n'
  out=cut(log)
  self.assertLessEqual(len(out),8000);self.assertTrue(out.startswith(error.rstrip('\n')))
  self.assertTrue(out.endswith('error: could not compile `w`\n'));self.assertIn('[... first error above',out)
  self.assertEqual(cut('short log\n'),'short log\n')
  # A key block cut by the head piece is masked there and does not swallow the end of the log.
  begin='-----BEGIN '+'RSA PRIVATE'+' KEY-----'
  end='-----END '+'RSA PRIVATE'+' KEY-----'
  out=cut('error: x\n'+begin+'\n'+'QUJD'*600+'\n'+end+'\n\n'+'warning: y\n'*2000+'final line\n')
  self.assertNotIn('QUJDQUJD',out);self.assertTrue(out.endswith('final line\n'))

 def test_unfinished_record_is_withheld_until_final_flush(self):
  out=[];parser=fixtures.host.CommandOutput([],out.append)
  parser.feed(b'finished without newline');self.assertEqual(out,[])
  parser.feed(final=True);self.assertEqual(out,['finished without newline'])

 def test_bounded_events_heartbeat_and_observed_slow_test(self):
  import threading
  clock=[100.0];wall=[1000.0];saved=[];job={'job_id':str(uuid.uuid4())}
  runner=types.SimpleNamespace(secrets=[],job_context=threading.local(),resource_progress=lambda j:saved.append(json.loads(json.dumps(j))))
  observer=fixtures.host.CommandObservation(runner,job,{'phase':'test','recipe':'fixed-test','kind':'test'},123,lambda:clock[0],lambda:wall[0])
  observer.flush();observer.feed(b'test fixture::slow ... ')
  clock[0]+=65;wall[0]+=65;observer.flush()
  self.assertEqual(job['execution_observation']['test_progress']['active']['observed_seconds'],65)
  observer.feed(b'ok\n');observer.flush(final=True,outcome='completed')
  result=job['execution_observation'];self.assertEqual(result['test_progress']['completed'],1)
  self.assertEqual(result['test_progress']['slowest'][0]['seconds'],65)
  self.assertEqual(result['state'],'terminal');self.assertEqual(result['heartbeat_at'],1065)
  for _ in range(100):observer.feed(b'x'*4095+b'\n')
  observer.flush(final=True,outcome='completed')
  self.assertLessEqual(len(job['execution_observation']['events']),32)
  self.assertGreater(job['execution_observation']['events'][0]['cursor'],1)

 def test_resource_pause_and_sampling_are_observational(self):
  import threading
  clock=[100.0];job={'job_id':str(uuid.uuid4())}
  resources=types.SimpleNamespace(lock=threading.RLock(),rows={'phase':{'state':'parked','container_id':'a'*64,'metrics':{'sampled_at':900,'memory':1024}}},elapsed_pause=lambda _:5)
  context=threading.local();context.phase_container='phase'
  runner=types.SimpleNamespace(secrets=[],job_context=context,resources=resources)
  observer=fixtures.host.CommandObservation(runner,job,{'phase':'compile_test','recipe':'fixed'},123,lambda:clock[0],lambda:1000)
  clock[0]+=10;observer.flush()
  result=job['execution_observation'];self.assertEqual(result['state'],'paused')
  self.assertEqual(result['paused_seconds'],5);self.assertEqual(result['execution_seconds'],5)
  self.assertEqual(result['container_id'],'a'*64)

 def test_real_command_streams_before_exit_and_private_output_is_absent(self):
  import threading,sys
  host=fixtures.host
  with tempfile.TemporaryDirectory()as directory:
   runner=host.Runner(directory);job={'job_id':str(uuid.uuid4())};seen=[]
   runner.resource_progress=lambda j:seen.append((time.monotonic(),json.loads(json.dumps(j))))
   runner.job_context.job=job;runner.job_context.observation_scope={'phase':'test','recipe':'fixture','kind':'test'}
   runner.command([sys.executable,'-c','import time; print("visible",flush=True); time.sleep(2.3); print("done")'])
   last=seen[-1][0]
   self.assertTrue(any('visible' in str(row['execution_observation'].get('events')) and at<last-.1 for at,row in seen))
   self.assertEqual(job['execution_observation']['outcome'],'completed')
   seen.clear()
   runner.command([sys.executable,'-c','print("private fixture")'],private_raw=True)
   self.assertEqual(seen,[])
   with self.assertRaisesRegex(RuntimeError,'fixed private command failed')as caught:
    runner.command([sys.executable,'-c','import sys; print("private fixture"); sys.exit(1)'],private_raw=True)
   self.assertNotIn('private fixture',str(caught.exception))

 def test_timeout_cancel_and_reporting_failure_preserve_execution(self):
  import sys
  host=fixtures.host
  with tempfile.TemporaryDirectory()as directory:
   runner=host.Runner(directory);job={'job_id':str(uuid.uuid4())}
   runner.job_context.job=job;runner.job_context.observation_scope={'phase':'test','recipe':'fixture','kind':'test'}
   with self.assertRaises(TimeoutError):runner.command([sys.executable,'-c','import time; time.sleep(5)'],timeout=.1)
   self.assertEqual(job['execution_observation']['outcome'],'timed_out')
   runner.cancel.set()
   with self.assertRaises(PermissionError):runner.command([sys.executable,'-c','import time; time.sleep(5)'])
   self.assertEqual(job['execution_observation']['outcome'],'cancelled')
   runner.cancel.clear()
   def unavailable(_):raise OSError('fixture persistence failure')
   runner.resource_progress=unavailable
   self.assertIn('survives',runner.command([sys.executable,'-c','print("survives")']))
   self.assertEqual(job['execution_observation']['reporting'],'unavailable')


class ObservationAuthorizationTests(MaintenanceTests):
 def install_job(self):
  job={'job_id':str(uuid.uuid4()),'status':'completed','phase':'done','operation':'check',
       'user_id':'codex-local','workspace':self.sid,'created_at':time.time(),'request_key':uuid.uuid4().hex,
       'execution_observation':{'heartbeat_at':time.time()-30,'next_cursor':4,'events':[
          {'cursor':3,'at':1000,'text':'third\n'},{'cursor':4,'at':1001,'text':'fourth\n'}]}}
  self.broker.jobs[job['job_id']]=job;self.broker._save(job);return job
 def test_cursor_authorization_gaps_and_restart(self):
  job=self.install_job();args={'job_id':job['job_id'],'log_cursor':0}
  result=self.call('v3_worker_job',args)['execution_observation']
  self.assertTrue(result['log_read']['gap']);self.assertTrue(result['stale'])
  args['log_cursor']=4
  self.assertEqual(self.call('v3_worker_job',args)['execution_observation']['log_read']['events'],[])
  with self.assertRaises(ValueError):self.call('v3_worker_job',args,{**self.trusted,'user_id':'other','local_caller':False,'administrator':False})
  for invalid in (-1,True,'4',2**63):
   with self.assertRaises(ValueError):self.call('v3_worker_job',{**args,'log_cursor':invalid})
  self.broker.shutdown();self.broker=fixtures.host.Broker(self.state,self.runner)
  result=self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':2})
  self.assertEqual([e['cursor']for e in result['execution_observation']['log_read']['events']],[3,4])
  self.assertEqual(result['execution_observation']['state'],'terminal')
 def test_concurrent_readers_do_not_consume_each_others_cursor(self):
  from concurrent.futures import ThreadPoolExecutor
  job=self.install_job()
  with ThreadPoolExecutor(max_workers=8)as pool:
   results=list(pool.map(lambda _:self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':3}),range(64)))
  self.assertTrue(all([e['cursor']for e in r['execution_observation']['log_read']['events']]==[4]for r in results))

 def test_running_restart_retains_cursor_and_never_replays(self):
  job=self.install_job();job["status"]="running";self.broker._save(job)
  self.broker.shutdown();self.broker=fixtures.host.Broker(self.state,self.runner)
  result=self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':4})
  self.assertEqual(result['status'],'interrupted')
  self.assertEqual(result['execution_state'],'terminal')
  self.assertEqual(result['execution_observation']['log_read']['events'],[])

 def test_restart_cancels_a_job_that_never_started(self):
  job=self.install_job();job.update(status="running",phase="admitted",execution_observation={});self.broker._save(job)
  old=self.install_job();old.update(status="interrupted",phase="admitted",execution_observation={},
                                    reason="broker restarted; no automatic replay");self.broker._save(old)
  # A queued job that never started survives the restart (a broker install's drain); one asked to cancel does not.
  waiting=self.install_job();waiting.update(status="queued",phase="queued",operation="build",execution_observation={});self.broker._save(waiting)
  # A queued check whose task is gone cannot be rebuilt, so the restart ends it with a reason.
  orphan=self.install_job();orphan.update(status="queued",phase="queued_check",check_task="check",execution_observation={});self.broker._save(orphan)
  dropped=self.install_job();dropped.update(status="queued",phase="queued",execution_observation={},cancel_request=True);self.broker._save(dropped)
  self.broker.shutdown();self.broker=fixtures.host.Broker(self.state,self.runner)
  self.assertNotIn(self.broker.jobs[waiting['job_id']]['status'],('cancelled','interrupted','uncertain'))
  self.assertEqual(self.broker.jobs[dropped['job_id']]['status'],'cancelled')
  self.assertEqual(self.broker.jobs[orphan['job_id']]['status'],'cancelled')
  self.assertIn('no longer open',self.broker.jobs[orphan['job_id']]['reason'])
  result=self.broker.jobs[job['job_id']]
  self.assertEqual(result['status'],'cancelled')
  self.assertIn('before the job started',result['reason'])
  # An earlier record keeps its receipt unchanged but counts as cancelled, so its task can reopen or end.
  self.assertEqual(self.broker.jobs[old['job_id']]['status'],'interrupted')
  self.assertTrue(fixtures.host.scheduler_module.unstarted_interruption(self.broker.jobs[old['job_id']]))
  # Interrupted mid-build before any deployment effect: nothing went live, so it may reopen or end too.
  self.assertTrue(fixtures.host.scheduler_module.unstarted_interruption({**old,'execution_history':[{'phase':'build'}]}))
  self.assertFalse(fixtures.host.scheduler_module.unstarted_interruption({**old,'phase':'deploying','effects_started':True}))
  self.assertFalse(fixtures.host.scheduler_module.unstarted_interruption({**old,'operation':'deploy'}))
  # A check interrupted while still queued for a worker (phase queued_check) never started either.
  self.assertTrue(fixtures.host.scheduler_module.unstarted_interruption({**old,'operation':'check','phase':'queued_check'}))
  self.assertTrue(fixtures.host.scheduler_module.unstarted_interruption({**old,'operation':'check','phase':'building_api'}))

 def test_restart_requeues_a_running_check_after_removing_its_containers(self):
  check=self.install_job();check.update(status="running",phase="checking_source",operation="check",check_task="check",
                                        phase_history=[{"phase":"checking_source","at":1}],execution_observation={});self.broker._save(check)
  build=self.install_job();build.update(status="running",phase="build",operation="build_deploy",
                                        phase_history=[{"phase":"build","at":1}],execution_observation={});self.broker._save(build)
  calls=[]
  def run(argv,**kw):
   calls.append(list(argv))
   return fixtures.host.subprocess.CompletedProcess(argv,0,stdout="c1\nc2\n" if argv[:2]==["docker","ps"] else "",stderr="")
  self.broker.shutdown()
  with patch.object(fixtures.host.subprocess,"run",run):
   self.broker=fixtures.host.Broker(self.state,self.runner)
  # The old container is removed before the check can run again, so it never runs twice.
  self.assertIn(["docker","ps","-aq","--filter","label=webagent.job="+check["job_id"]],calls)
  self.assertIn(["docker","rm","-f","c1","c2"],calls)
  restored=self.broker.jobs[check["job_id"]]
  # Its task is gone in this fixture, so the queued-check rebuild ends it with a reason, never as interrupted.
  self.assertEqual(restored["status"],"cancelled");self.assertIn("no longer open",restored["reason"])
  self.assertEqual(self.broker.jobs[build["job_id"]]["status"],"interrupted")

 def test_an_install_stop_keeps_a_running_check_for_requeue_but_revokes_release_work(self):
  check=self.install_job();check.update(status="running",phase="checking_source",operation="check",check_task="test",
                                        phase_history=[{"phase":"checking_source","at":1}],execution_observation={});self.broker._save(check)
  asked=self.install_job();asked.update(status="running",phase="checking_source",operation="check",check_task="test",cancel_request=True,
                                        phase_history=[{"phase":"checking_source","at":1}],execution_observation={});self.broker._save(asked)
  build=self.install_job();build.update(status="running",phase="build",operation="build_deploy",
                                        phase_history=[{"phase":"build","at":1}],execution_observation={});self.broker._save(build)
  self.broker.request_shutdown()
  # The check is not revoked, so its stop error leaves it running and the restarted broker queues it again.
  kept=self.broker.jobs[check["job_id"]]
  self.assertTrue(kept.get("shutdown_requeue"));self.assertFalse(kept.get("revoked"))
  # A check someone asked to cancel, and release work, are still revoked by the stop.
  self.assertTrue(self.broker.jobs[asked["job_id"]].get("revoked"));self.assertFalse(self.broker.jobs[asked["job_id"]].get("shutdown_requeue"))
  self.assertTrue(self.broker.jobs[build["job_id"]].get("revoked"));self.assertFalse(self.broker.jobs[build["job_id"]].get("shutdown_requeue"))

 def test_a_refused_install_notes_the_task_holding_the_installed_broker(self):
  if self.broker.events is None:self.skipTest("event log unavailable")
  (self.broker.event_spool/"1-0000000000000000.json").write_text(json.dumps({"kind":"install_refused","at":time.time(),
   "detail":{"tree":"b"*64,"reason":"installed broker belongs to another task","holder_task":"task-a","holder_session":"Chat form tool"}}))
  with patch.object(self.broker.scheduler.board,"call") as call:
   self.broker.steward_tick()
  posted=[c.args[0] for c in call.call_args_list if c.args and c.args[0].get("action")=="post"]
  self.assertEqual([p["to_task"] for p in posted],["task-a"]);self.assertIn("refused",posted[0]["text"])

 def test_job_containers_carry_their_job_label(self):
  label=fixtures.host.label_job_container
  self.assertEqual(label(["docker","run","--rm","img"],{"job_id":"j1"}),["docker","run","--label","webagent.job=j1","--rm","img"])
  self.assertEqual(label(["docker","create","img"],{"job_id":"j1"}),["docker","create","--label","webagent.job=j1","img"])
  self.assertEqual(label(["docker","ps"],{"job_id":"j1"}),["docker","ps"])
  self.assertEqual(label(["docker","run","img"],None),["docker","run","img"])

 def test_concurrent_saves_of_one_job_never_fail(self):
  from concurrent.futures import ThreadPoolExecutor
  job=self.install_job()
  with ThreadPoolExecutor(max_workers=8)as pool:
   list(pool.map(lambda _:self.broker._save(job),range(200)))
  self.assertEqual(json.loads((self.broker.state/(job['job_id']+'.json')).read_text())['job_id'],job['job_id'])
  self.assertEqual(list(self.broker.state.glob(job['job_id']+'.tmp*')),[])

 def test_release_confirmed_not_installed_has_no_live_effect(self):
  live=fixtures.host.scheduler_module.live_effect
  job={'status':'failed','effects_started':True}
  self.assertTrue(live(job))
  self.assertFalse(live({**job,'operator_not_installed_at':1.0}))
  self.assertFalse(live({**job,'status':'completed'}))
  self.assertFalse(live({'status':'failed'}))

 def test_failed_job_that_never_installed_has_no_live_effect(self):
  live=fixtures.host.scheduler_module.live_effect
  held={'status':'failed','effects_started':True,
        'phase_history':[{'phase':'frontend_tests'},{'phase':'waiting_publication'},{'phase':'finished'}]}
  self.assertFalse(live(held))
  self.assertTrue(live({**held,'phase_history':held['phase_history']+[{'phase':'installing_prepared_assets'}]}))
  self.assertTrue(live({**held,'phase_history':[{'phase':'stopping_loop'}]}))
  self.assertTrue(live({**held,'status':'uncertain'}))

 def test_wait_state_and_expired_authority(self):
  job=self.install_job();job['status']='running';job['resource_waiting']={'state':'waiting','since':time.time(),'phase':'test'}
  result=self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':0})
  self.assertEqual(result['execution_state'],'resource_waiting')
  self.assertEqual(result['execution_observation']['state'],'resource_waiting')
  with self.assertRaises(ValueError):
   self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':0},{**self.trusted,'lease_until':0})

 def test_actual_phase_precedes_first_command_and_unknown_is_explicit(self):
  job=self.install_job();job.pop('execution_observation');job['status']='running'
  result=self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':0})
  self.assertEqual(result['execution_state'],'unavailable')
  job['active_verification']={'id':'bounded-check','phase':'compile_test'}
  result=self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':0})
  self.assertEqual(result['phase'],'compile_test')
  self.assertEqual(result['execution_state'],'preparing')
  self.assertEqual(result['execution_observation']['reporting'],'unavailable')

 def test_cursor_poll_does_not_repeat_legacy_log_or_load_queue_archives(self):
  job=self.install_job();job['log']='retained terminal log'
  with patch.object(self.broker,'_queue_preflight',side_effect=AssertionError('cursor poll must not inspect archives')):
   result=self.call('v3_worker_job',{'job_id':job['job_id'],'log_cursor':4})
  self.assertNotIn('log',result);self.assertTrue(result['legacy_log_omitted'])
  self.assertEqual(self.call('v3_worker_job',{'job_id':job['job_id']})['log'],'retained terminal log')


class CommandReturnBoundaryTests(unittest.TestCase):
 def test_unobserved_protocol_and_binary_exports_keep_their_output_contract(self):
  import sys,io
  with tempfile.TemporaryDirectory()as directory:
   runner=fixtures.host.Runner(directory)
   self.assertEqual(runner.command([sys.executable,'-c','print("x"*20000)']),"x"*20000+"\n")
   runner.job_context.job={'job_id':str(uuid.uuid4())}
   runner.job_context.observation_scope={'phase':'test','recipe':'fixture','kind':'test'}
   out=io.BytesIO()
   runner.command([sys.executable,'-c','import sys; sys.stdout.buffer.write(bytes([255])*100)'],output_file=out)
   self.assertEqual(out.getvalue(),bytes([255])*100)
   self.assertNotIn('execution_observation',runner.job_context.job)

 def test_active_test_identity_cannot_disclose_a_secret_prefix(self):
  import threading
  runner=types.SimpleNamespace(secrets=['fixture::slow '+'... ok'],job_context=threading.local())
  job={};observer=fixtures.host.CommandObservation(runner,job,{'phase':'test','recipe':'fixed','kind':'test'},123)
  observer.feed(b'test namespace::fixture::slow ... ')
  self.assertIsNone(observer.active)
  self.assertNotIn('fixture::slow',json.dumps(job))
  observer.feed(b'ok\n');observer.flush(final=True,outcome='completed')
  self.assertNotIn('fixture::slow',json.dumps(job))

 def test_a_compile_check_shows_an_error_that_names_a_credential_word(self):
  """#1009: the message, file and line of both errors were hidden, because their lines ended with "cookie"."""
  text=b"src/a.rs:7:3: error[E0061]: missing argument: cookie\n  --> src/a.rs:7:3\npassword=hunter22\nvalue-of-a-secret\n-----BEGIN PRIVATE "+b"KEY-----\nabc\n-----END PRIVATE "+b"KEY-----\n"
  def read(job):
   seen=[];parser=fixtures.host.CommandOutput(["value-of-a-secret"],seen.append,fixtures.host.readable_check(job));parser.feed(text,final=True);return"".join(seen)
  shown=read({"operation":"check","check_task":"crate"})
  self.assertEqual(shown,read({"operation":"check","check_task":"check_group"}))  # checks run together
  self.assertTrue(shown.startswith("src/a.rs:7:3: error[E0061]: missing argument: cookie\n  --> src/a.rs:7:3\n"),shown)
  for hidden in("hunter22","value-of-a-secret","abc"):self.assertNotIn(hidden,shown)
  for job in({"operation":"build_deploy"},{"operation":"check","check_task":"ui_test"}):self.assertIn("[redacted credential line]",read(job))
 def test_active_name_inspection_does_not_consume_sensitive_continuation(self):
  import threading
  runner=types.SimpleNamespace(secrets=[],job_context=threading.local())
  job={};observation=fixtures.host.CommandObservation(runner,job,{'phase':'test','kind':'test','recipe':'fixture'},1)
  observation.feed(('token'+'=\n').encode())
  observation.feed(b'test namespace::fixture ... ')
  self.assertIsNone(observation.active)
  self.assertTrue(observation.parser.sensitive_continuation)
  observation.feed(b'ok\n');observation.flush(final=True,outcome='completed')
  self.assertNotIn('namespace::fixture',json.dumps(job))

class SourceControlContractTests(unittest.TestCase):
 @unittest.skipUnless(ADMINISTRATOR_PACK,"needs the Administrator pack")
 def test_source_control_is_a_native_ability_with_its_closed_tool_list(self):
  native=["source_remote_read","source_remote_commit","source_site_create","source_site_status",
          "source_preview_start","source_preview_stop","source_publish","source_rollback"]
  tools=["repository_access","git_tool","resolve_conflict","commit_and_push",*native]
  folder=ABILITIES/"Administrator/git_control"
  self.assertEqual(json.loads((folder/"git_control.json").read_bytes())["tools"],tools)
  # Git Control runs in the Rust tool worker; no executable package ships with it.
  self.assertFalse((folder/"plugin.json").exists())
  self.assertEqual(sorted(p.name for p in folder.glob("*.py")),[])


class TerminalScratchRetentionTests(unittest.TestCase):
 """Terminal job scratch expires without touching retry, open or retained evidence."""
 def setUp(self):
  self.host=module("build_host_scratch",Path(__file__).resolve().parents[1]/"build-service/host.py")
 def job(self,ident,status="completed",created_at=0):
  return {"job_id":ident,"status":status,"created_at":created_at,"task_id":"task-"+ident}
 def item(self,ident,**extra):
  return {"key":ident.replace("-","")[:64],"job_id":ident,"task_id":"task-"+ident,"status":"closed",**extra}
 def eligible(self,jobs,work):
  return [pair[0] for pair in self.host.terminal_scratch_jobs(jobs,work)]

 def test_container_mounts_batches_and_projects(self):
  calls=[]
  class Runner:
   def command(self,argv,timeout=0,private_raw=False):
    calls.append(argv)
    return "".join('[{"Source":"/mnt/%s/%s","Destination":"/x"}]\n'%(len(calls),index) for index,_ in enumerate(argv[4:]))+'[]\n'
  rows=self.host.container_mounts(Runner(),[str(index)for index in range(70)])
  self.assertEqual([32,32,6],[len(argv)-4 for argv in calls])
  self.assertEqual(70,len(rows))
  self.assertTrue(all("--format" in argv for argv in calls))
  self.assertEqual(Path("/mnt/1/0"),rows[0])
 def test_terminal_job_scratch_is_eligible(self):
  job=self.job("11111111-1111-1111-1111-111111111111",status="cancelled")
  self.assertEqual([job["job_id"]],self.eligible({job["job_id"]:job},{job["job_id"]:self.item(job["job_id"])}))
 def test_two_newest_completed_jobs_are_retained(self):
  jobs={ident:self.job(ident,created_at=index)for index,ident in enumerate((
   "11111111-1111-1111-1111-111111111111","22222222-2222-2222-2222-222222222222","33333333-3333-3333-3333-333333333333"))}
  work={ident:self.item(ident)for ident in jobs}
  self.assertEqual(["11111111-1111-1111-1111-111111111111"],self.eligible(jobs,work))
 def test_resume_source_and_its_chain_are_retained(self):
  source="11111111-1111-1111-1111-111111111111";middle="22222222-2222-2222-2222-222222222222"
  jobs={source:self.job(source,created_at=1),middle:self.job(middle,created_at=2),
   "33333333-3333-3333-3333-333333333333":self.job("33333333-3333-3333-3333-333333333333",created_at=3),
   "44444444-4444-4444-4444-444444444444":{**self.job("44444444-4444-4444-4444-444444444444",status="failed",created_at=4),
    "packaging_resume":{"source_job_id":middle}},
   "55555555-5555-5555-5555-555555555555":{**self.job("55555555-5555-5555-5555-555555555555",status="failed",created_at=5),
    "packaging_resume":{"source_job_id":source}}}
  work={ident:self.item(ident)for ident in jobs}
  self.assertEqual([],self.eligible(jobs,work))
 def test_open_task_notice_and_failed_job_are_retained(self):
  open_job=self.job("11111111-1111-1111-1111-111111111111")
  noticed=self.job("22222222-2222-2222-2222-222222222222")
  failed=self.job("33333333-3333-3333-3333-333333333333",status="failed")
  running=self.job("44444444-4444-4444-4444-444444444444",status="running")
  jobs={job["job_id"]:job for job in (open_job,noticed,failed,running)}
  work={open_job["job_id"]:self.item(open_job["job_id"],status="open"),
   noticed["job_id"]:self.item(noticed["job_id"],leftover_notice={"id":"n"*64,"reviewed_at":None}),
   failed["job_id"]:self.item(failed["job_id"]),running["job_id"]:self.item(running["job_id"])}
  self.assertEqual([],self.eligible(jobs,work))
 def test_expired_failure_and_trimmed_task_are_eligible(self):
  old=self.job("11111111-1111-1111-1111-111111111111",status="failed");old["finished_at"]=1000
  recent=self.job("22222222-2222-2222-2222-222222222222",status="failed");recent["finished_at"]=90000
  trimmed=self.job("33333333-3333-3333-3333-333333333333",status="cancelled")
  jobs={job["job_id"]:job for job in (old,recent,trimmed)}
  work={old["job_id"]:self.item(old["job_id"]),recent["job_id"]:self.item(recent["job_id"])}
  self.assertEqual([old["job_id"],trimmed["job_id"]],[pair[0]for pair in self.host.terminal_scratch_jobs(jobs,work,100000,86400)])


class CheckoutWriteTests(unittest.TestCase):
    """Stream D2: File Manager checkout edits through the broker, and the authorship journal."""
    def setUp(self):
        self.release=fixtures.host.release
        self.folder=tempfile.TemporaryDirectory();self.root=Path(self.folder.name)/"code";self.root.mkdir()
        (self.root/"ui").mkdir();(self.root/"ui/a.txt").write_text("one\n")
    def tearDown(self):self.folder.cleanup()
    def write(self,**args):
        return self.release.checkout_write(str(self.root),{"action":"write","encoding":"utf-8",**args})
    def test_saves_only_over_the_loaded_bytes_and_never_protected_paths(self):
        import hashlib,os
        old=hashlib.sha256(b"one\n").hexdigest()
        with self.assertRaisesRegex(ValueError,"File changed"):self.write(path="ui/a.txt",content="two\n",expected_sha256="0"*64)
        result,changes=self.write(path="/live-checkout/ui/a.txt",content="two\n",expected_sha256=old)
        self.assertEqual((self.root/"ui/a.txt").read_text(),"two\n")
        self.assertEqual(result["path"],"/live-checkout/ui/a.txt");self.assertEqual(changes,[("ui/a.txt",result["sha256"],False)])
        result,_=self.write(path="ui/new.txt",content="new",expected_sha256="")
        self.assertEqual((self.root/"ui/new.txt").read_text(),"new")
        # A new file's missing folders are created (checkout_edit of a new path).
        self.write(path="ui/deep/er/new.txt",content="n",expected_sha256="")
        self.assertEqual((self.root/"ui/deep/er/new.txt").read_text(),"n")
        with self.assertRaises(FileNotFoundError):self.write(path="ui/none/a.txt",content="n",expected_sha256=old)
        self.assertFalse((self.root/"ui/none").exists())
        with self.assertRaisesRegex(ValueError,"disappeared"):self.write(path="ui/gone.txt",content="x",expected_sha256=old)
        for bad in (".git/config","data/x","v3/runtime/x","ui/.v3-file-x","../x","/etc/passwd","ui//a.txt","target/x","build-jobs/x"):
            with self.assertRaises(ValueError,msg=bad):self.write(path=bad,content="x",expected_sha256="")
        # A link is never followed, for the file or a folder on the way.
        os.symlink("/etc/hostname",self.root/"ui/link.txt");os.symlink(str(self.root/"ui"),self.root/"alias")
        with self.assertRaises((ValueError,OSError)):self.write(path="ui/link.txt",content="x",expected_sha256=hashlib.sha256(b"").hexdigest())
        with self.assertRaises(OSError):self.write(path="alias/a.txt",content="x",expected_sha256=hashlib.sha256(b"two\n").hexdigest())
        with self.assertRaises(ValueError):self.release.checkout_write(str(self.root),{"action":"write","path":"ui/a.txt","content":"x","encoding":"utf-8","expected_sha256":"","extra":1})
        with self.assertRaisesRegex(ValueError,"one MiB"):self.write(path="ui/big.txt",content="x"*(1024*1024+1),expected_sha256="")
        self.assertFalse(any(p.name.startswith(".v3-")for p in (self.root/"ui").iterdir()))
    def test_create_rename_and_delete_keep_their_guards(self):
        create=lambda path,kind:self.release.checkout_write(str(self.root),{"action":"create","path":path,"kind":kind})
        create("ui/folder","dir");create("ui/folder/b.txt","file")
        with self.assertRaises(FileExistsError):create("ui/folder/b.txt","file")
        rename=lambda a,b:self.release.checkout_write(str(self.root),{"action":"rename","path":a,"new_path":b})
        with self.assertRaises(FileExistsError):rename("ui/a.txt","ui/folder/b.txt")
        result,changes=rename("ui/a.txt","ui/folder/a.txt")
        self.assertEqual(changes,[("ui/a.txt",None,True),("ui/folder/a.txt",None,True)])
        (self.root/"ui/folder/.cache").mkdir()
        delete=lambda path:self.release.checkout_write(str(self.root),{"action":"delete","path":path})
        with self.assertRaisesRegex(ValueError,"protected"):delete("ui/folder")
        self.assertTrue((self.root/"ui/folder/a.txt").exists())
        (self.root/"ui/folder/.cache").rmdir()
        self.assertEqual(delete("ui/folder")[1],[("ui/folder",None,True)])
        self.assertFalse((self.root/"ui/folder").exists())
    def test_broker_action_needs_an_administrator_and_journals_the_author(self):
        import threading
        broker=types.SimpleNamespace(runner=types.SimpleNamespace(git_lock=threading.Lock()))
        journal=Path(self.folder.name)/"authorship.jsonl"
        with patch.object(fixtures.host,"SOURCE",self.root),patch.object(fixtures.host,"AUTHORSHIP",journal):
            with self.assertRaises(PermissionError):
                fixtures.host.Broker.checkout_write(broker,{"action":"create","path":"ui/x","kind":"file"},{"user_id":"u","session_id":"s"})
            self.assertFalse((self.root/"ui/x").exists())
            fixtures.host.Broker.checkout_write(broker,{"action":"create","path":"ui/x","kind":"file"},{"user_id":"admin-id","session_id":"s","administrator":True})
            entry=json.loads(journal.read_text().splitlines()[-1])
            self.assertEqual((entry["kind"],entry["path"],entry["author"]["user_id"],entry["action"]),("file_manager","ui/x","admin-id","create"))
            with self.assertRaises(PermissionError):
                fixtures.host.Broker.authorship_adopt(broker,{"action":"authorship_adopt","paths":["ui/a.txt"],"reason":"r"},{"user_id":"admin-id","session_id":"s","administrator":True})
            for bad in ({"paths":["/etc/x"],"reason":"r"},{"paths":["a/../b"],"reason":"r"},{"paths":[],"reason":"r"},{"paths":["a"],"reason":""}):
                with self.assertRaises(ValueError,msg=repr(bad)):
                    fixtures.host.Broker.authorship_adopt(broker,{"action":"authorship_adopt",**bad},{"user_id":"t480","local_caller":True})
    def test_preflight_report_lists_hand_edits_until_adopted(self):
        import subprocess
        run=lambda *argv:subprocess.run(["git","-C",str(self.root),*argv],check=True,capture_output=True)
        run("init","-q");run("config","user.email","t@example.test");run("config","user.name","t")
        (self.root/"ui/b.txt").write_text("b\n");(self.root/"ui/own.txt").write_text("o\n")
        run("add","-A");run("commit","-q","-m","base")
        journal=Path(self.folder.name)/"authorship.jsonl"
        broker=types.SimpleNamespace(runner=types.SimpleNamespace(git_lock=__import__("threading").Lock()))
        with patch.object(fixtures.host,"SOURCE",self.root),patch.object(fixtures.host,"AUTHORSHIP",journal):
            report=lambda:fixtures.host.Broker.authorship_report(broker,{"ui/own.txt"})
            self.assertEqual(report()["count"],0)
            # A journaled File Manager edit passes; a hand edit is listed; the task's own path is not.
            fixtures.host.Broker.checkout_write(broker,{"action":"write","path":"ui/a.txt","content":"x","encoding":"utf-8",
                "expected_sha256":__import__("hashlib").sha256(b"one\n").hexdigest()},{"user_id":"admin-id","session_id":"s","administrator":True})
            (self.root/"ui/b.txt").write_text("hand\n");(self.root/"ui/own.txt").write_text("task\n")
            value=report()
            self.assertEqual((value["mode"],value["unjournaled"],value["count"],value["changed"]),("report",["ui/b.txt"],1,2))
            # An operator adoption clears it.
            fixtures.host.Broker.authorship_adopt(broker,{"action":"authorship_adopt","paths":["ui/b.txt"],"reason":"edited over SSH"},{"user_id":"t480","session_id":"s","local_caller":True})
            self.assertEqual(report()["unjournaled"],[])
            # An entry older than the path's last commit no longer counts.
            entries=[json.loads(line)for line in journal.read_text().splitlines()]
            journal.write_text("".join(json.dumps({**e,"at":e["at"]-3600})+"\n"for e in entries))
            run("add","ui/b.txt");run("commit","-q","-m","b");(self.root/"ui/b.txt").write_text("again\n")
            self.assertEqual(report()["unjournaled"],["ui/a.txt","ui/b.txt"])
            with patch.dict(fixtures.host.CONFIG["scheduler"],{"authorship_gate":"off"}):
                self.assertEqual(report(),{"mode":"off"})
    def test_journal_keeps_thirty_days_once_large(self):
        journal=Path(self.folder.name)/"authorship.jsonl"
        old=json.dumps({"at":time.time()-40*24*3600,"kind":"adopted","path":"x","author":{}})+"\n"
        journal.write_text(old*(fixtures.host.AUTHORSHIP_MAX_BYTES//len(old)+1))
        with patch.object(fixtures.host,"AUTHORSHIP",journal):
            fixtures.host.journal_authorship("adopted",[("y",None,False)],{"user_id":"t480"})
        lines=journal.read_text().splitlines()
        self.assertEqual([json.loads(l)["path"]for l in lines],["y"])
    def test_config_accepts_only_known_gate_modes(self):
        # The service account is looked up by name; stub it so the test never depends on host users.
        patcher=patch.object(config.pwd,"getpwnam",side_effect=ConfigurationTests().account);patcher.start();self.addCleanup(patcher.stop)
        for mode in ("report","enforce","off"):
            self.assertEqual(mode,config.validate({**config.defaults(),"scheduler":{"authorship_gate":mode}})["scheduler"]["authorship_gate"])
        self.assertEqual("report",config.validate(config.defaults())["scheduler"]["authorship_gate"])
        for bad in ("warn",True,None):
            with self.assertRaises(ValueError,msg=repr(bad)):config.validate({**config.defaults(),"scheduler":{"authorship_gate":bad}})


class CheckoutGitTests(unittest.TestCase):
    """Stream D3: File Manager Git runs in a one-shot operator container started by the broker."""
    def setUp(self):
        import pwd,os
        # The check may run as a uid with no passwd entry; stub user lookups so these tests never depend on host users.
        user=types.SimpleNamespace(pw_name="operator",pw_uid=os.getuid(),pw_gid=os.getgid(),pw_dir="/tmp")
        for name in ("getpwuid","getpwnam"):
            patcher=patch.object(pwd,name,return_value=user);patcher.start();self.addCleanup(patcher.stop)
    def broker(self,stdout,returncode=0,lock=None):
        import threading,subprocess
        calls=[]
        def run(argv,input=None,**kwargs):
            calls.append((argv,input))
            return subprocess.CompletedProcess(argv,returncode,stdout,b"failed with secret-token-value")
        runner=types.SimpleNamespace(git_lock=lock or threading.Lock(),secrets=[],
            inspect=lambda name:{"Image":"sha256:"+"1"*64,"HostConfig":{"NetworkMode":"bridge"}})
        return types.SimpleNamespace(runner=runner),calls,run
    def call(self,broker,args,trusted=None):
        trusted=trusted or {"user_id":"admin-id","session_id":"s","administrator":True}
        return fixtures.host.Broker.checkout_git(broker,args,trusted)
    def test_runs_the_app_git_code_as_the_operator_with_the_token_on_stdin_only(self):
        import pwd,os
        broker,calls,run=self.broker(b'{"status":"success","output":{"branch":"main"}}\n')
        repository={"token":"secret-token-value","url":"https://example.test/r.git"}
        with patch.object(fixtures.host.subprocess,"run",side_effect=run),patch.dict(fixtures.host.CONFIG,{"source_owner":pwd.getpwuid(os.getuid()).pw_name}):
            value=self.call(broker,{"git":{"action":"git_tool","operation":"push"},"repository":repository})
        self.assertEqual(value,{"status":"success","output":{"branch":"main"}})
        argv,stdin=calls[0]
        self.assertEqual(argv[-2:],["sha256:"+"1"*64,"--checkout-git"])
        self.assertEqual(argv[argv.index("--user")+1],f"{os.getuid()}:{os.getgid()}")
        for flag in ("--read-only","--rm","no-new-privileges:true"):self.assertIn(flag,argv)
        self.assertEqual(argv[argv.index("--cap-drop")+1],"ALL")
        self.assertFalse(any("secret-token-value"in a for a in argv))
        self.assertEqual(json.loads(stdin),{"arguments":{"action":"git_tool","operation":"push"},"trusted":{"repository":repository}})
    def test_refusals_and_failures_never_show_the_token(self):
        import pwd,os
        broker,calls,run=self.broker(b"",returncode=1)
        with patch.object(fixtures.host.subprocess,"run",side_effect=run),patch.dict(fixtures.host.CONFIG,{"source_owner":pwd.getpwuid(os.getuid()).pw_name}):
            with self.assertRaises(PermissionError):self.call(broker,{"git":{"action":"git_status"}},{"user_id":"u","session_id":"s"})
            for bad in ({"git":{"action":"git_rm"}},{"git":"git_status"},{"git":{"action":"git_status"},"extra":1},{"git":{"action":"git_status"},"repository":"x"}):
                with self.assertRaises(ValueError,msg=repr(bad)):self.call(broker,bad)
            self.assertEqual(calls,[])
            value=self.call(broker,{"git":{"action":"git_commit","message":"m"},"repository":{"token":"secret-token-value"}})
        self.assertEqual((value["status"],value["uncertain"]),("error",True))
        self.assertNotIn("secret-token-value",value["output"])
    def test_reads_do_not_wait_for_the_checkout_lock(self):
        import pwd,os,threading
        lock=threading.Lock();lock.acquire()
        broker,calls,run=self.broker(b'{"status":"success","output":{}}\n',lock=lock)
        with patch.object(fixtures.host.subprocess,"run",side_effect=run),patch.dict(fixtures.host.CONFIG,{"source_owner":pwd.getpwuid(os.getuid()).pw_name}):
            self.assertEqual(self.call(broker,{"git":{"action":"git_status"}})["status"],"success")
        lock.release()
    def test_owner_action_removes_group_write_setgid_and_needs_the_operator(self):
        import pwd,os,threading,subprocess,stat as st
        real=subprocess.run
        # Only the setfacl program is replaced: missing (as in the test container) or succeeding (as on the host).
        def setfacl(missing):
            def run(argv,*a,**k):
                if argv[0]!="setfacl":return real(argv,*a,**k)
                if missing:raise FileNotFoundError(2,"No such file or directory","setfacl")
                return subprocess.CompletedProcess(argv,0,b"",b"")
            return run
        for missing in (True,False):
            with self.subTest(setfacl_missing=missing),tempfile.TemporaryDirectory() as folder:
                root=Path(folder);git=root/".git";(git/"hooks").mkdir(parents=True);(git/"objects"/"ab").mkdir(parents=True)
                subprocess.run(["git","init","-q",str(root)],check=True)
                os.chmod(git/"hooks",0o2775);os.chmod(git/"config",0o664)
                (git/"objects"/"ab"/"cd").write_text("x");os.chmod(git/"objects"/"ab"/"cd",0o400);os.chmod(git/"objects"/"ab",0o700)
                broker=types.SimpleNamespace(runner=types.SimpleNamespace(git_lock=threading.Lock()))
                owner=lambda:fixtures.host.Broker.checkout_git_owner(broker,{"action":"checkout_git_owner"},{"user_id":"t480","local_caller":True})
                with patch.object(fixtures.host,"SOURCE",root),patch.dict(fixtures.host.CONFIG,{"source_owner":pwd.getpwuid(os.getuid()).pw_name}),\
                        patch.object(fixtures.host.subprocess,"run",side_effect=setfacl(missing)):
                    with self.assertRaises(PermissionError):fixtures.host.Broker.checkout_git_owner(broker,{"action":"checkout_git_owner"},{"user_id":"admin","administrator":True})
                    if missing:
                        # A failed access-list removal is a failed action, never "done".
                        with self.assertRaisesRegex(RuntimeError,"access lists failed"):owner()
                    else:
                        value=owner();self.assertEqual((value["status"],value["acl_removed"]),("done",True))
                for path in (git/"hooks",git/"config"):
                    mode=path.stat().st_mode
                    self.assertFalse(mode&(st.S_IWGRP|st.S_IWOTH|st.S_ISGID),path)
                    self.assertTrue(mode&st.S_IROTH,path)
                # Stream D3 fix: files the operator's Git writes later stay readable, old ones too.
                self.assertTrue((git/"objects"/"ab"/"cd").stat().st_mode&st.S_IROTH)
                self.assertTrue((git/"objects"/"ab").stat().st_mode&st.S_IXOTH)
                shared=subprocess.run(["git","-C",str(root),"config","core.sharedRepository"],capture_output=True,text=True).stdout.strip()
                self.assertEqual(shared,"0644")



class SocketMountTests(unittest.TestCase):
    """Stream D5: with the worker container the API and loop mount only their socket folders and the
    API runs without its launcher, capabilities or checkout writes; switched off, as before."""
    FOLDERS=("build","host","files","board","control","worker-c","ability-live","promote","worker","browser","worker-legacy")
    def host(self,runtime,api=True):
        mounts=[{"Type":"bind","Source":str(runtime),"Target":"/runtime","ReadOnly":False},
                {"Type":"bind","Source":"/srv/c","Target":"/code","ReadOnly":not api},
                {"Type":"bind","Source":"/srv/s","Target":"/state","ReadOnly":False}]
        if not api:mounts.append({"Type":"bind","Source":"/srv/gate","Target":"/runtime/gate","ReadOnly":False})
        return {"Mounts":mounts,"CapAdd":list(fixtures.host.LAUNCHER_CAPS),"CapDrop":["ALL"],"GroupAdd":[] if api else ["1105"]}
    def runtime(self,folder):
        for name in self.FOLDERS:(Path(folder)/name).mkdir()
        (Path(folder)/"local-models-link").symlink_to(Path(folder)/"host")
        return Path(folder)
    def test_external_api_mounts_only_its_socket_folders_and_runs_without_capabilities(self):
        with tempfile.TemporaryDirectory() as folder:
            runtime=self.runtime(folder)
            config,host=fixtures.host.runtime_layout({"Cmd":["/usr/local/bin/webagent-v3","--launch"],"User":""},self.host(runtime),"api",True,runtime)
        mounts={m["Target"]:m for m in host["Mounts"]}
        # local-models is absent here (optional service folder); promote, the old worker, browser and
        # worker-legacy are never mounted.
        self.assertEqual(set(mounts),{"/code","/state","/runtime/build","/runtime/host","/runtime/files","/runtime/board",
                                      "/runtime/worker-c","/runtime/control","/runtime/ability-live"})
        for name in ("build","host","files","board","worker-c"):self.assertTrue(mounts["/runtime/"+name]["ReadOnly"],name)
        for name in ("control","ability-live"):self.assertFalse(mounts["/runtime/"+name]["ReadOnly"],name)
        self.assertEqual(mounts["/runtime/build"]["Source"],str(runtime/"build"))
        self.assertTrue(mounts["/code"]["ReadOnly"])
        self.assertEqual(host["CapAdd"],[]);self.assertEqual(host["CapDrop"],["ALL"]);self.assertEqual(host["GroupAdd"],["1105"])
        self.assertEqual(config["User"],str(fixtures.host.CONFIG["app_uid"])+":"+str(fixtures.host.CONFIG["app_gid"]))
        self.assertEqual(config["Cmd"],["/usr/local/bin/webagent-v3"])
    def test_external_loop_keeps_its_gate_and_has_no_file_service(self):
        with tempfile.TemporaryDirectory() as folder:
            runtime=self.runtime(folder);(runtime/"local-models").mkdir()
            config,host=fixtures.host.runtime_layout({"Cmd":["/usr/local/bin/webagent-v3"],"User":"1100:1100"},self.host(runtime,api=False),"loop",True,runtime)
        mounts={m["Target"]:m for m in host["Mounts"]}
        self.assertEqual(set(mounts),{"/code","/state","/runtime/gate","/runtime/build","/runtime/host","/runtime/board",
                                      "/runtime/local-models","/runtime/worker-c","/runtime/control","/runtime/ability-live"})
        self.assertEqual(mounts["/runtime/gate"]["Source"],"/srv/gate");self.assertTrue(mounts["/code"]["ReadOnly"])
        self.assertEqual((config,host["GroupAdd"],host["CapAdd"]),({"Cmd":["/usr/local/bin/webagent-v3"],"User":"1100:1100"},["1105"],list(fixtures.host.LAUNCHER_CAPS)))
    def test_billing_folder_reaches_only_the_api_and_may_be_missing(self):
        def layout(host,role):
            _,host=fixtures.host.runtime_layout({"Cmd":["/usr/local/bin/webagent-v3"],"User":"1100:1100"},host,role,True,runtime)
            fixtures.host.validate_container_mounts(host)
            return host,[(m["Source"],m["ReadOnly"]) for m in host["Mounts"] if "billing" in m["Target"]]
        with tempfile.TemporaryDirectory() as folder:
            runtime=self.runtime(folder);billing=runtime/"billing"
            self.assertEqual(layout(self.host(runtime),"api")[1],[])
            billing.mkdir()
            api,mounted=layout(self.host(runtime),"api")
            self.assertEqual(mounted,[(str(billing),True)])
            self.assertEqual(layout(self.host(runtime,api=False),"loop")[1],[])
            # A loop container that somehow had it loses it at its next release.
            self.assertEqual(layout(api,"loop")[1],[])
            # The service was removed: the next release drops the previous container's mount.
            billing.rmdir()
            self.assertEqual(layout(api,"api")[1],[])
            billing.symlink_to(runtime/"host")
            self.assertEqual(layout(api,"api")[1],[])
    def test_switched_off_restores_the_whole_runtime_and_the_launcher(self):
        with tempfile.TemporaryDirectory() as folder:
            runtime=self.runtime(folder)
            config,host=fixtures.host.runtime_layout({"Cmd":["/usr/local/bin/webagent-v3"],"User":"1100:1100"},self.host(runtime),"api",True,runtime)
            host["Binds"]=[str(runtime/"board")+":/runtime/board:ro","/srv/x:/opt/x"]
            config,host=fixtures.host.runtime_layout(config,host,"api",False,runtime)
        mounts={m["Target"]:m for m in host["Mounts"]}
        self.assertEqual(set(mounts),{"/code","/state","/runtime"})
        self.assertEqual((mounts["/runtime"]["Source"],mounts["/runtime"]["ReadOnly"],mounts["/code"]["ReadOnly"]),(str(runtime),False,False))
        self.assertEqual(host["Binds"],["/srv/x:/opt/x"])
        self.assertEqual((config["User"],config["Cmd"],host["CapAdd"],host["GroupAdd"]),
                         ("",["/usr/local/bin/webagent-v3","--launch"],fixtures.host.LAUNCHER_CAPS,[]))
        fixtures.host.validate_container_mounts(host)
    def test_app_runtime_launcher_retries_once_and_logs_the_full_error(self):
        """12-18: runc failed to start the one-shot container under load and the release skipped it after one try."""
        import io,contextlib,types
        layout={"/runtime":Path("/r"),"/state":Path("/s"),"/workspaces":Path("/w")}
        long_error="OCI runtime create failed: runc create failed: unable to start container process "+"x"*400
        def runner(failures):
            calls=[]
            def command(argv,timeout):
                calls.append(argv)
                if len(calls)<=failures:raise RuntimeError(long_error)
            return types.SimpleNamespace(command=command,secrets=()),calls
        quiet=patch.object(fixtures.host.subprocess,"run")
        with patch.object(fixtures.host._config_module,"layout",return_value=layout),patch.object(fixtures.host.time,"sleep"),quiet:
            fake,calls=runner(1);out=io.StringIO()
            with contextlib.redirect_stdout(out):fixtures.host.Runner.prepare_app_runtime(fake,"image")
            self.assertEqual(len(calls),2)
            self.assertNotIn("skipped",out.getvalue())
            fake,calls=runner(2);out=io.StringIO()
            with patch.object(fixtures.host,"app_runtime_ready",return_value=True),contextlib.redirect_stdout(out):
                fixtures.host.Runner.prepare_app_runtime(fake,"image")
            self.assertEqual(len(calls),2)
            self.assertIn("x"*400,out.getvalue())
            self.assertIn("skipped",out.getvalue())
            fake,calls=runner(2)
            with patch.object(fixtures.host,"app_runtime_ready",return_value=False),contextlib.redirect_stdout(io.StringIO()):
                with self.assertRaises(RuntimeError):fixtures.host.Runner.prepare_app_runtime(fake,"image")
    def test_prepare_app_runtime_sets_the_launcher_owners_and_never_follows_links(self):
        owners={}
        def fchown(fd,uid,gid):owners[os.readlink("/proc/self/fd/"+str(fd))]=(uid,gid)
        app,work,worker=fixtures.host.CONFIG["app_uid"],fixtures.host.WORK_GID,fixtures.host.CONFIG["worker_uid"]
        with tempfile.TemporaryDirectory() as folder,patch.object(fixtures.host.os,"fchown",fchown):
            runtime,state,workspaces=(str(Path(folder)/name) for name in ("runtime","state","workspaces"))
            for path in (runtime,state,workspaces):os.mkdir(path)
            fixtures.host.prepare_app_runtime(runtime,state,workspaces)
            control=Path(runtime,"control")
            self.assertEqual((control/"shutoff").read_bytes(),b"1")
            (control/"shutoff").write_bytes(b"0");fixtures.host.prepare_app_runtime(runtime,state,workspaces)
            self.assertEqual((control/"shutoff").read_bytes(),b"0")
            fixtures.host.prepare_app_runtime(runtime,state,workspaces,reset_shutoff=True)
            self.assertEqual((control/"shutoff").read_bytes(),b"1")
            modes={name:stat.S_IMODE(os.stat(Path(runtime,name)).st_mode) for name in ("control","worker-c","ability-live")}
            self.assertEqual(modes,{"control":0o710,"worker-c":0o750,"ability-live":0o755})
            self.assertEqual(stat.S_IMODE(os.stat(control/"dispatch.lock").st_mode),0o640)
            self.assertEqual(owners[str(control)],(app,work));self.assertEqual(owners[str(control/"shutoff")],(app,work))
            self.assertEqual(owners[str(Path(runtime,"worker-c"))],(worker,work));self.assertEqual(owners[workspaces],(1101,work))
            self.assertEqual(owners[state],(app,fixtures.host.CONFIG["app_gid"]))
            (control/"shutoff").unlink();(control/"shutoff").symlink_to(Path(folder)/"elsewhere")
            with self.assertRaises(OSError):fixtures.host.prepare_app_runtime(runtime,state,workspaces)
            self.assertFalse((Path(folder)/"elsewhere").exists())
    def test_worker_body_takes_the_runtime_from_the_layout_when_the_api_has_only_socket_folders(self):
        with tempfile.TemporaryDirectory() as folder:
            api={"Image":"sha256:"+"2"*64,"Config":{"Env":["V3_EXTERNAL_WORKER=1"]},
                 "Mounts":[{"Destination":"/runtime/worker-c","Source":folder+"/worker-c"},{"Destination":"/workspaces","Source":"/srv/w"},
                           {"Destination":"/code","Source":"/srv/c"}]}
            with patch.object(fixtures.host,"app_runtime",lambda:Path(folder)):
                body=fixtures.host.worker_container_body(api,"sha256:"+"2"*64)
        mounts={m["Target"]:m for m in body["HostConfig"]["Mounts"]}
        self.assertEqual((mounts["/runtime/worker"]["Source"],mounts["/runtime/control"]["Source"]),(folder+"/worker-c",folder+"/control"))
class WorkerContainerTests(unittest.TestCase):
    """Stream D4: the worker container follows the API, off by default, never fails a release."""
    def api(self,runtime,external=True):
        env=["PATH=/usr/bin","V3_ADMIN_PASSWORD_FILE=/state/x","PROVIDER_TOKEN=secret-value"]+(["V3_EXTERNAL_WORKER=1"]if external else[])
        return {"Image":"sha256:"+"2"*64,"Config":{"Env":env},
                "Mounts":[{"Destination":"/runtime","Source":str(runtime)},{"Destination":"/workspaces","Source":"/srv/w"},
                          {"Destination":"/code","Source":"/srv/c"},{"Destination":"/state","Source":"/srv/s"},
                          {"Destination":"/opt/v3/assets","Source":"/srv/a"},{"Destination":"/opt/v3/abilities","Source":"/srv/ab"}]}
    def test_container_has_no_state_no_app_secrets_and_its_own_identity(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder)/"browser").mkdir()
            body=fixtures.host.worker_container_body(self.api(folder),"sha256:"+"2"*64)
        mounts={m["Target"]:m for m in body["HostConfig"]["Mounts"]}
        self.assertNotIn("/state",mounts)
        self.assertEqual(set(mounts),{"/code","/opt/v3/assets","/opt/v3/abilities","/workspaces","/runtime/worker","/runtime/control","/runtime/browser"})
        for target in ("/code","/opt/v3/assets","/opt/v3/abilities","/runtime/control"):self.assertTrue(mounts[target]["ReadOnly"],target)
        self.assertEqual(mounts["/runtime/worker"]["Source"],folder+"/worker-c")
        self.assertFalse(any("secret-value"in e or "ADMIN" in e for e in body["Env"]))
        self.assertIn("V3_BROWSER_HOST=/runtime/browser/host.sock",body["Env"])
        self.assertEqual(body["User"],str(fixtures.host.CONFIG["worker_uid"])+":1105")
        host=body["HostConfig"]
        self.assertEqual((host["ReadonlyRootfs"],host["CapDrop"],host["SecurityOpt"],host["NetworkMode"]),
                         (True,["ALL"],["no-new-privileges:true"],"webagent-worker"))
        limits=fixtures.host.capacity_limits("worker")
        self.assertEqual((host["Memory"],host["PidsLimit"],host["CpuShares"]),(limits["memory_bytes"],limits["pids_limit"],config.cpu_shares(50)))
        self.assertEqual(body["Cmd"],["/usr/local/bin/webagent-v3","--tool-worker"])
    def test_worker_ephemeral_ports_are_narrow_and_clear_of_previews(self):
        # The command sandbox builds one connect rule per port of this range and refuses to start a
        # command when the range reaches the preview ports (20000-29999).
        with tempfile.TemporaryDirectory() as folder:
            body=fixtures.host.worker_container_body(self.api(folder),"sha256:"+"2"*64)
        low,high=map(int,body["HostConfig"]["Sysctls"]["net.ipv4.ip_local_port_range"].split())
        self.assertEqual((low,high-low+1),(32768,4096));self.assertGreater(low,29999)
        self.assertNotEqual(low%2,high%2)  # the kernel's advice: ends of different parity
    def test_worker_turns_off_multipath_tcp(self):
        # Commands use plain TCP only.
        with tempfile.TemporaryDirectory() as folder:
            body=fixtures.host.worker_container_body(self.api(folder),"sha256:"+"2"*64)
        self.assertEqual(body["HostConfig"]["Sysctls"]["net.mptcp.enabled"],"0")
    def test_worker_turns_off_fast_open_and_ping_sockets(self):
        with tempfile.TemporaryDirectory() as folder:
            body=fixtures.host.worker_container_body(self.api(folder),"sha256:"+"2"*64)
        sysctls=body["HostConfig"]["Sysctls"]
        self.assertEqual((sysctls["net.ipv4.tcp_fastopen"],sysctls["net.ipv4.ping_group_range"]),("0","1 0"))
    def test_releases_use_the_external_layout_only_when_switched_on_and_ready(self):
        env=lambda name,ready:fixtures.host.external_worker_env(["A=1","V3_TOOL_SOCKET=/old","V3_EXTERNAL_WORKER=1"],name,ready)
        api,loop=fixtures.host.TARGETS
        self.assertEqual(env(api,False),["A=1"]);self.assertEqual(env(loop,False),["A=1"])
        self.assertEqual(env(api,True),["A=1","V3_TOOL_SOCKET=/runtime/worker-c/tools.sock","V3_EXTERNAL_WORKER=1"])
        self.assertEqual(env(loop,True),["A=1","V3_TOOL_SOCKET=/runtime/worker-c/tools.sock"])
        runner=fixtures.host.Runner();runner.command=lambda *a,**k:"[]"
        with tempfile.TemporaryDirectory() as folder:
            firewall=Path(folder)/"worker-firewall.sh"
            with patch.object(fixtures.host,"WORKER_FIREWALL",firewall):
                for switch in (None,False,True):
                    policy={**fixtures.host.CONFIG["scheduler"]};policy.pop("worker_container",None)
                    if switch is not None:policy["worker_container"]=switch
                    with patch.dict(fixtures.host.CONFIG,{"scheduler":policy}):
                        self.assertFalse(runner.worker_external_ready())
                        firewall.write_text("#!/bin/sh\n")
                        self.assertEqual(runner.worker_external_ready(),switch is True)
                        def missing(*a,**k):raise RuntimeError("no such network")
                        runner.command=missing
                        self.assertFalse(runner.worker_external_ready())
                        runner.command=lambda *a,**k:"[]";firewall.unlink()
        self.assertFalse(fixtures.host._config_module.scheduler_defaults()["worker_container"])
        with self.assertRaises(ValueError):config.validate({**config.defaults(),"scheduler":{"worker_container":"on"}})
    def sync(self,api,previous,healthy=True):
        calls=[]
        class Runner:
            secrets=[]
            def inspect(self,name):return api
            def inspect_recovery(self,name):return previous if name==fixtures.host.WORKER else None
            def create_body(self,body,as_name):calls.append(("create",as_name))
            def stop(self,name,seconds=30):calls.append(("stop",name))
            def rename(self,name,target):calls.append(("rename",name,target))
            def start(self,name):calls.append(("start",name))
            def healthy(self,name,image):return healthy
            def command(self,argv,**kwargs):return fixtures.host.WORKER+"-pre-build-old\n"
            def remove(self,name):calls.append(("remove",name))
        job={"job_id":"j"*36}
        broker=types.SimpleNamespace(runner=Runner(),_save=lambda job:None)
        with tempfile.TemporaryDirectory() as folder:
            api["Mounts"][0]["Source"]=folder
            fixtures.host.Broker._sync_worker(broker,job)
        return job["worker_sync"],calls
    def test_sync_follows_the_api_and_never_raises(self):
        W=fixtures.host.WORKER
        # API with the layout and no worker yet: created, started, checked.
        status,calls=self.sync(self.api("/x"),None)
        self.assertEqual(status["status"],"completed");self.assertIn(("start",W),calls)
        # An older worker: replaced, one backup kept, older backups removed.
        status,calls=self.sync(self.api("/x"),{"Image":"sha256:"+"9"*64,"State":{"Running":True}})
        self.assertEqual(status["rollback"],W+"-pre-build-"+"j"*36);self.assertIn(("remove",W+"-pre-build-old"),calls)
        # API without the layout (switch off, or a rollback to an API with its own worker): stopped.
        status,calls=self.sync(self.api("/x",external=False),{"Image":"sha256:"+"2"*64,"State":{"Running":True}})
        self.assertEqual((status["status"],calls),("stopped",[("stop",W)]))
        self.assertEqual(self.sync(self.api("/x",external=False),None)[0]["status"],"off")
        # An unhealthy new worker: the previous one is restored, the release is not failed.
        status,calls=self.sync(self.api("/x"),{"Image":"sha256:"+"9"*64,"State":{"Running":True}},healthy=False)
        self.assertEqual((status["status"],status["restored"]),("failed",True))
        self.assertIn(("rename",W+"-pre-build-"+"j"*36,W),calls)
        self.assertEqual(fixtures.host.capacity_role("/"+W),"worker")
    def taken_back(self,lost=False,external=True,sick=False,all_sick=False):
        """A release moves the worker onto its image and is then taken back; `lost`: the earlier worker
        cannot be started, `sick`: it starts and never gets healthy, `all_sick`: nor does a new one."""
        H=fixtures.host;W,job_id=H.WORKER,"j"*36;old,new="sha256:"+"1"*64,"sha256:"+"2"*64;live={"image":new,"external":True}
        boxes={W:{"Id":"old","Image":old,"State":{"Status":"running","Running":True}}}
        with tempfile.TemporaryDirectory() as folder:
            def state(name,value):boxes[name]["State"]={"Status":value,"Running":value=="running"}
            class Runner:
                secrets=[]
                def inspect(r,name):
                    api=self.api(folder,external=live["external"]);api["Image"]=live["image"];return api
                def inspect_recovery(r,name):return boxes.get(name) or ({"State":{"Status":"running"}} if name in H.TARGETS else None)
                def create_body(r,body,as_name):
                    r.free(as_name);boxes[as_name]={"Id":"made "+live["image"][-1],"Image":live["image"]};state(as_name,"created")
                def free(r,name):
                    # Docker refuses a name that is taken; this left the worker stopped on 01-01 (job 84eb434a).
                    if name in boxes:raise RuntimeError("Conflict. The container name is already in use")
                def stop(r,name,seconds=30):state(name,"exited")
                def rename(r,name,target):r.free(target);boxes[target]=boxes.pop(name)
                def start(r,name):
                    if lost and live["image"]==old and boxes[name]["Id"]=="old":raise RuntimeError("fixture start failure")
                    state(name,"running")
                def healthy(r,name,image):return boxes[name]["State"]["Running"] and boxes[name]["Image"]==image and not(sick and boxes[name]["Id"]=="old")and not(all_sick and live["image"]==old)
                def command(r,argv,**kwargs):return ""
                def remove(r,name):
                    if boxes[name]["State"]["Running"]:raise RuntimeError("cannot remove a running container")
                    del boxes[name]
            job={"job_id":job_id,"reason":"a late test failed","status":"running"}
            def back(job):live.update(image=old,external=external);return {"restored_release_id":"before"}
            broker=types.SimpleNamespace(runner=Runner(),_save=lambda job:None,lock=threading.RLock(),
                ui_publication=types.SimpleNamespace(auto_restore_args=lambda job:{"request_id":"r"},auto_restore_backend=back))
            for name in ("_sync_worker","_restore_worker","_restore_browser","_stopped_containers"):
                setattr(broker,name,types.MethodType(getattr(H.Broker,name),broker))
            broker._sync_worker(job);self.assertEqual((job["worker_sync"]["status"],boxes[W]["Image"]),("completed",new))
            with patch.object(H,"broker_log"):H.Broker._auto_restore(broker,job)
        return job,boxes,W
    def test_an_automatic_restore_brings_the_worker_of_the_version_before_back(self):
        job,boxes,W=self.taken_back()
        self.assertEqual((boxes[W]["Id"],boxes[W]["State"]["Status"]),("old","running"))
        self.assertEqual((job["worker_sync"]["status"],job["automatic_rollback"]["status"]),("restored","restored"))
        self.assertEqual(boxes[W+"-failed-build-"+"j"*36]["Id"],"made 2");self.assertNotIn("not running",job["reason"])
    def test_an_automatic_restore_makes_a_new_worker_when_the_earlier_one_does_not_start(self):
        for fault in ("lost","sick"):
            with self.subTest(fault):
                job,boxes,W=self.taken_back(**{fault:True})
                self.assertEqual((boxes[W]["Id"],boxes[W]["State"]["Status"]),("made 1","running"))
                self.assertEqual((job["worker_sync"]["status"],job["automatic_rollback"]["status"]),("completed","restored"))
    def test_the_earlier_worker_starts_again_when_a_new_one_fails_too(self):
        job,boxes,W=self.taken_back(all_sick=True)
        self.assertEqual((boxes[W]["Id"],boxes[W]["State"]["Status"]),("old","running"))
        self.assertEqual((job["worker_sync"]["status"],job["worker_sync"]["restored"]),("failed",True))
        # The release's own worker stays for a look at it; the second new one is gone.
        self.assertEqual({name:box["Id"]for name,box in boxes.items()},{W:"old",W+"-failed-build-"+"j"*36:"made 2"})
    def test_an_automatic_restore_brings_the_worker_back_before_the_browser(self):
        # A browser that does not get healthy takes up to 90 s; the worker must not wait for it.
        for back,order in ((True,["worker","browser"]),(False,["worker","new worker","browser"])):
            done=[];job={"job_id":"j"*36,"reason":"a late test failed","status":"running"}
            broker=types.SimpleNamespace(lock=threading.RLock(),_save=lambda job:None,_stopped_containers=lambda job:[],
                _restore_worker=lambda job:done.append("worker")or back,_sync_worker=lambda job:done.append("new worker"),
                _restore_browser=lambda job:done.append("browser"),ui_publication=types.SimpleNamespace(
                    auto_restore_args=lambda job:{"request_id":"r"},auto_restore_backend=lambda job:{}))
            fixtures.host.Broker._auto_restore(broker,job);self.assertEqual(done,order)
    def test_an_automatic_restore_leaves_the_worker_stopped_when_the_api_runs_its_own(self):
        job,boxes,W=self.taken_back(external=False)
        self.assertEqual((boxes[W]["Id"],boxes[W]["State"]["Status"]),("old","exited"))
        self.assertEqual((job["worker_sync"]["status"],job["automatic_rollback"]["status"]),("off","restored"))
