"""Independent cache assertions: actual compiled inputs and complete artifact bytes govern reuse."""
import shlex
import contextlib,hashlib,importlib.util,json,subprocess,tempfile,time,types,unittest,unittest.mock,uuid
from unittest.mock import patch
from pathlib import Path
import test_admin_build as fixtures
spec=importlib.util.spec_from_file_location("scheduler_executor",Path(__file__).parents[1]/"build-service/executor.py")
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
# A completed compile and suite, as a job receipt records them.
FINISHED_ENGINE=[{"phase":phase,"recipe":recipe,"outcome":"completed","seconds":1.0}for phase,recipe in
    (("compile_test","engine:rust1.90:compile_test"),("test","engine:rust1.90:test"),("compile_release","engine:rust1.90:release"))]
class CacheTests(unittest.TestCase):
    """Use real archives/files to distinguish runtime assets from compiled dependencies."""
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name);self.job={"job_id":str(uuid.uuid4())}
        # The check sandbox's disk is far below the executor's 5 GiB reserve; report a build host's free space (tests that need a short disk patch their own).
        disk=unittest.mock.patch.object(module.shutil,"disk_usage",return_value=types.SimpleNamespace(total=2**40,used=0,free=2**40));disk.start();self.addCleanup(disk.stop)
        self.extra={"v3/src/main.rs":"fn main() {}","v3/config/embedded.json":"compiled value",
            "v3/abilities/Core/example/example.skill.md":"guidance"}
        self.blob=fixtures.context(extra=self.extra)
        self.worker=module.Executor(types.SimpleNamespace(execution_entries=fixtures.host.Runner.execution_entries,compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64}),None,{"state_root":str(self.root)})
        self.artifacts=self.root/"execution"/self.job["job_id"]/"output/artifacts";self.artifacts.mkdir(parents=True)
        (self.artifacts/"webagent-v3").write_bytes(b"verified compiler output")
        registry=self.artifacts/"optimization-cargo/registry";registry.mkdir(parents=True);(registry/"cache").write_bytes(b"verified registry")
        tests=self.artifacts/"tests";tests.mkdir();(tests/"webagent_v3-0123456789abcdef").write_bytes(b"verified test output")
        support=self.artifacts/"test-support/debug/webagent-context-service";support.parent.mkdir(parents=True);support.write_bytes(b"debug official service")
        service=tests/"service-0123456789abcdef";service.write_bytes(b"integration service")
        def entry(path,target,source,kind):
            return {"file":path.relative_to(self.artifacts).as_posix(),"sha256":hashlib.sha256(path.read_bytes()).hexdigest(),"package_id":"official","target_name":target,"source_path":source,"kind":kind}
        import json
        manifest={"schema_version":1,"tests":[entry(tests/"webagent_v3-0123456789abcdef","webagent-v3","/build/src/main.rs",["bin"]),entry(service,"service","/build/crates/context-service/tests/service.rs",["test"])],"support":{**entry(support,"webagent-context-service","/build/crates/context-service/src/main.rs",["bin"]),"destination":"target/debug/webagent-context-service","profile":"debug"}}
        (self.artifacts/"test-manifest.json").write_text(json.dumps(manifest))
        self.worker.retain_engine(self.job,self.blob,{"/build/src/main.rs","/build/config/embedded.json"},self.worker.artifact_hashes(self.artifacts))
    def tearDown(self):
        """Remove only this test's private artifact/state directory."""
        self.temp.cleanup()
    def candidate(self,extra):
        """Preserve required archive inputs and vary explicit dependency/asset bytes."""
        return fixtures.context(extra={**self.extra,**extra})
    def output(self):
        """Give each attempted lookup an independent copy destination."""
        path=self.root/uuid.uuid4().hex;path.mkdir();return path
    def test_runtime_guidance_change_reuses_all_verified_artifacts(self):
        """A guidance edit does not change core compilation or drop registry/test attestations."""
        cached=self.worker.cached_engine(self.candidate({"v3/abilities/Core/example/example.skill.md":"new guidance"}),self.output())
        self.assertIsNotNone(cached)
        self.assertEqual(self.worker.artifact_hashes(cached[0]),self.worker.artifact_hashes(self.artifacts))
    def test_changed_or_new_rust_input_requires_compilation(self):
        """Added code is as significant as changed existing code for reuse decisions."""
        for changed in [{"v3/src/main.rs":"fn main(){panic!()}"},
            {"v3/src/new.rs":"fn new(){}"},{"v3/Cargo.lock":"different lock"},
            {"v3/abilities/Core/mcp/service/main.rs":"fn main(){}"}]:
            self.assertIsNone(self.worker.cached_engine(self.candidate(changed),self.output()))
    def test_embedded_json_is_a_compile_dependency(self):
        """File extensions cannot conceal a compiler-declared JSON dependency."""
        self.assertIsNone(self.worker.cached_engine(self.candidate({"v3/config/embedded.json":"changed compile value"}),self.output()))
    def test_relative_cargo_dependencies_include_embedded_inputs(self):
        """Real Cargo relative paths retain the same complete local dependency closure."""
        self.worker.retain_engine(self.job,self.blob,{"src/main.rs","config/../config/embedded.json",
            "/output/cargo/registry/src/external/lib.rs"},self.worker.artifact_hashes(self.artifacts))
        self.assertIsNone(self.worker.cached_engine(self.candidate({"v3/config/embedded.json":"changed"}),self.output()))
    def test_missing_or_escaped_local_dependency_fails_closed(self):
        """A successful compiler cannot attest files outside its captured application."""
        for name in ("src/missing.rs","../private"):
            with self.assertRaises(ValueError):
                self.worker.retain_engine(self.job,self.blob,{name},self.worker.artifact_hashes(self.artifacts))
    def test_dep_info_comments_are_not_source_paths(self):
        """Actual Cargo environment records cannot be confused with local file dependencies."""
        target=self.root/"dep-info";folder=target/"debug/deps";folder.mkdir(parents=True)
        (folder/"fixture.d").write_text("/output/fixture: src/main.rs config/embedded.json\n# env-dep:CARGO_MANIFEST_DIR=/build\n# env-dep:OUT_DIR=/output/generated\n")
        self.assertEqual(self.worker.compiler_dependencies(target),{"src/main.rs","config/embedded.json"})
    def previous_cargo_cache(self):
        """Create terminal phase evidence and an exact captured source for a private cache fixture."""
        import threading
        previous=str(uuid.uuid4());state=self.root/(previous+".json")
        state.write_text(__import__("json").dumps({"job_id":previous,"status":"failed","compiler_recipe":self.worker.compiler_recipe(),"phase_timings":FINISHED_ENGINE}))
        folder=self.root/previous;folder.mkdir();(folder/"candidate.tar").write_bytes(self.blob)
        execution=self.root/"execution"/previous
        fixtures.host.release.extract(execution/"source",self.blob,fixtures.host.context_digest)
        target=execution/"output/target";deps=target/"debug/deps";deps.mkdir(parents=True)
        (deps/"fixture.d").write_text("output: src/main.rs config/embedded.json\n# env-dep:CARGO_MANIFEST_DIR=/build\n")
        (deps/"dependency.rlib").write_bytes(b"compatible dependency objects")
        cargo=execution/"output/cargo";cargo.mkdir();(cargo/"registry-cache").write_bytes(b"locked registry bytes")
        self.worker.runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)
            for name in ("execution_entries","execution_application_blob","execution_source_digest","execution_source_digest_blob")})
        self.worker.runner.compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64}
        self.worker.resources=types.SimpleNamespace(lock=threading.RLock(),rows={name:{
            "job_id":previous,"phase":name,"state":"finished","profile":profile}
            for name,profile in {"compile_test":"engine:rust1.90:compile_test",
                "test":"engine:rust1.90:test","compile_release":"engine:rust1.90:release"}.items()})
        return previous,execution
    def test_seed_reads_phase_completion_from_the_receipt_not_the_bounded_ledger(self):
        """The resource ledger keeps only recent phases; a full build evicts its own compile rows."""
        self.previous_cargo_cache();self.worker.resources.rows.clear()
        self.assertTrue(self.worker.seed_cargo_cache(self.job,self.blob,self.output()))
    def test_compatible_dependency_cache_is_copied_without_certifying_artifacts(self):
        """A post-compilation failure may seed dependency objects, while root outputs still require rebuilding."""
        previous,folder=self.previous_cargo_cache();output=self.output()
        self.assertTrue(self.worker.seed_cargo_cache(self.job,self.blob,output))
        self.assertEqual(self.job["cargo_cache_reuse"],previous)
        self.assertEqual((output/"target/debug/deps/dependency.rlib").read_bytes(),b"compatible dependency objects")
        self.assertFalse((output/"artifacts").exists())
    def test_missing_or_different_compiler_recipe_never_seeds_old_objects(self):
        import json
        previous,_=self.previous_cargo_cache();receipt=self.root/(previous+".json")
        for recipe in (None,module.RUST+":single-job:debug0:complete-tests-v6"):
            value={"job_id":previous,"status":"failed"}
            if recipe is not None:value["compiler_recipe"]=recipe
            receipt.write_text(json.dumps(value));output=self.output()
            self.assertFalse(self.worker.seed_cargo_cache(self.job,self.blob,output))
            self.assertFalse((output/"cargo").exists());self.assertFalse((output/"target").exists())
            # Every skipped candidate and the final miss carry a content-free reason.
            self.assertIn({"job_id":previous,"reason":"compiler_recipe_differs"},self.job["cargo_cache_rejections"])
            self.assertEqual(self.job["cargo_cache_seed"]["decision"],"miss");self.assertEqual(self.job["cargo_cache_seed"]["reason"],"no_compatible_execution")
    def test_rejected_verified_resume_does_not_relabel_old_compiler_cache(self):
        import json
        from unittest.mock import patch
        old_recipe=module.RUST+":single-job:debug0:complete-tests-v6"
        self.job["compiler_recipe"]=old_recipe
        self.worker.runner.execution_application_blob=fixtures.host.Runner.execution_application_blob
        receipt={"inputs_sha256":fixtures.host.context_digest(self.worker.runner.execution_application_blob(self.blob))[0],"artifacts":self.worker.artifact_hashes(self.artifacts),"test_proof":{"executor_sha256":"old executor"},"log":"old tests"}
        (self.artifacts.parent.parent/"verified.json").write_text(json.dumps(receipt))
        with patch.object(self.worker,"validate_compiler_recipe",return_value=False):
            with self.assertRaisesRegex(ValueError,"Retained verification"):
                self.worker.engine(self.job,self.blob,None,lambda blob:fixtures.host.context_digest(blob)[0])
        self.assertEqual(self.job["compiler_recipe"],old_recipe)
    def test_completed_artifact_recipe_names_parallel_compiler(self):
        import json
        receipt=next((self.root/"engine-artifacts").glob("*.json"))
        self.assertEqual(json.loads(receipt.read_text())["recipe"],self.worker.compiler_recipe())
        self.assertIn(":mold1.10.1:",self.worker.compiler_recipe())
    def test_dependency_cache_rejects_changed_embedded_input_and_incomplete_phase(self):
        """Measured phase completion alone cannot override the compiler input closure."""
        self.previous_cargo_cache()
        self.assertFalse(self.worker.seed_cargo_cache(self.job,self.candidate({"v3/config/embedded.json":"changed"}),self.output()))
        previous=next(p.stem for p in self.root.glob("*.json")if p.stem!=self.job["job_id"])
        self.assertIn({"job_id":previous,"reason":"compiled_non_rust_input_changed:failed_job_needs_identical_inputs"},self.job["cargo_cache_rejections"])
        incomplete=[{**p,"outcome":"failed"}if p["phase"]=="test"else p for p in FINISHED_ENGINE]
        (self.root/(previous+".json")).write_text(__import__("json").dumps({"job_id":previous,"status":"failed","compiler_recipe":self.worker.compiler_recipe(),"phase_timings":incomplete}))
        self.assertFalse(self.worker.seed_cargo_cache(self.job,self.blob,self.output()))
        self.assertIn({"job_id":previous,"reason":"compile_test_suite_or_release_not_completed"},self.job["cargo_cache_rejections"])
    def test_dependency_cache_rejects_source_drift_and_symlinks(self):
        """Caches are private captured inputs; filesystem substitution cannot seed a compiler."""
        previous,folder=self.previous_cargo_cache()
        link=folder/"output/target/debug/deps/escaped";link.symlink_to("/etc/passwd")
        with self.assertRaisesRegex(ValueError,"symlink"):
            self.worker.seed_cargo_cache(self.job,self.blob,self.output())
        link.unlink();(folder/"source/v3/src/main.rs").write_text("changed source")
        output=self.output()
        self.assertFalse(self.worker.seed_cargo_cache(self.job,self.blob,output))
        self.assertFalse((output/"cargo").exists());self.assertFalse((output/"target").exists())
        self.assertEqual(self.job["cargo_cache_rejections"],[{"job_id":previous,"reason":"previous_execution_source_differs_from_candidate"}])
    def test_rebased_candidate_skips_previous_cache_without_copying_it(self):
        previous,folder=self.previous_cargo_cache();output=self.output()
        path=folder/"source/v3/ui/chat/chat.css";path.parent.mkdir(parents=True);path.write_text("original UI snapshot")
        self.assertFalse(self.worker.seed_cargo_cache(self.job,self.blob,output))
        self.assertNotIn("cargo_cache_reuse",self.job)
        self.assertFalse((output/"cargo").exists());self.assertFalse((output/"target").exists())
        self.assertEqual(self.job["cargo_cache_rejections"],[{"job_id":previous,"reason":"previous_execution_source_differs_from_candidate"}])
    def changed_seed(self,changes,status="completed",**receipt):
        """A completed previous execution and a job whose captured source differs by changes."""
        import json,os
        previous,folder=self.previous_cargo_cache()
        (self.root/(previous+".json")).write_text(json.dumps({"job_id":previous,"status":status,"compiler_recipe":self.worker.compiler_recipe(),"phase_timings":FINISHED_ENGINE,**receipt}))
        old=10**18;newest=old+5*10**9
        for path in (folder/"source").rglob("*"):
            if path.is_file():os.utime(path,ns=(old,old))
        for path in (folder/"output/target").rglob("*"):
            if path.is_file():os.utime(path,ns=(newest,newest))
        blob=self.candidate(changes);job=self.root/uuid.uuid4().hex;output=job/"output";output.mkdir(parents=True)
        fixtures.host.release.extract(job/"source",blob,fixtures.host.context_digest)
        for path in (job/"source").rglob("*"):
            if path.is_file():os.utime(path,ns=(1,1))
        return previous,blob,job,old,newest
    def test_changed_rust_input_seeds_and_only_changed_files_look_newer(self):
        """Unchanged files take the previous mtimes; changed and new files postdate every seeded object."""
        previous,blob,job,old,newest=self.changed_seed({"v3/src/main.rs":"fn main(){println!()}","v3/src/new.rs":"fn new(){}"})
        self.assertTrue(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
        seed=self.job["cargo_cache_seed"]
        self.assertEqual((seed["job_id"],seed["decision"],seed["rust_inputs_differing"],seed["files_newer"]),(previous,"changed_rust_inputs",2,2))
        self.assertEqual((job/"output/target/debug/deps/dependency.rlib").read_bytes(),b"compatible dependency objects")
        self.assertEqual((job/"source/v3/config/embedded.json").stat().st_mtime_ns,old)
        for name in ("src/main.rs","src/new.rs"):self.assertGreater((job/"source/v3"/name).stat().st_mtime_ns,newest)
        self.assertFalse((job/"output/cargo").exists())
    def test_changed_embedded_input_seeds_only_from_a_completed_execution(self):
        previous,blob,job,old,newest=self.changed_seed({"v3/config/embedded.json":"changed"})
        self.assertTrue(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
        self.assertEqual((self.job["cargo_cache_seed"]["decision"],self.job["cargo_cache_seed"]["rust_inputs_differing"]),("changed_rust_inputs",0))
        self.assertGreater((job/"source/v3/config/embedded.json").stat().st_mtime_ns,newest)
    def test_changed_rust_input_never_seeds_from_unsafe_candidates(self):
        """Failed or other-mode executions fall back to snapshots, as do changed manifests or deleted inputs whose
        third-party lock entries cannot be compared (this fixture's lock is not TOML); see the split-release tests."""
        for changes,status,receipt in [({"v3/src/main.rs":"fn main(){1;}"},"failed",{}),({"v3/src/main.rs":"fn main(){1;}"},"completed",{"release_mode":"stable"}),
            ({"v3/src/main.rs":"fn main(){1;}","v3/Cargo.toml":"changed manifest"},"completed",{}),({"v3/src/main.rs":"fn main(){1;}","v3/crates/new/Cargo.toml":"[package]"},"completed",{})]:
            self.job={"job_id":str(uuid.uuid4())}
            _,blob,job,_,_=self.changed_seed(changes,status,**receipt)
            self.assertFalse(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
            self.assertFalse((job/"output/target").exists())
        previous,blob,job,_,_=self.changed_seed({})
        self.extra.pop("v3/src/main.rs");(job/"source/v3/src/main.rs").unlink()
        self.assertFalse(self.worker.seed_cargo_cache(self.job,self.candidate({}),job/"output"))
    def split_release(self,serde="1.0.0"):
        """A completed execution, then a member-only split: src/moved.rs moves into a new crate and the lock gains
        that member; serde's crates.io entry stays unless serde= changes it."""
        lock='version = 4\n\n[[package]]\nname = "serde"\nversion = "%s"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "aa"\n'
        self.extra={**self.extra,"v3/Cargo.lock":lock%"1.0.0","v3/src/moved.rs":"pub fn moved(){}"};self.blob=fixtures.context(extra=self.extra)
        self.extra.pop("v3/src/moved.rs")
        previous,blob,job,old,newest=self.changed_seed({"v3/Cargo.lock":lock%serde+'\n[[package]]\nname = "webagent-new"\nversion = "0.1.0"\n',
            "v3/crates/new/Cargo.toml":'[package]\nname="webagent-new"\n',"v3/crates/new/src/lib.rs":"pub fn moved(){}"})
        # A unit whose dep-info names the moved file, with its fingerprint and incremental state.
        target=self.root/"execution"/previous/"output/target/debug"
        (target/"deps/webagent_v3-00aa11bb.d").write_text("/output/target/debug/deps/webagent_v3-00aa11bb: /build/src/main.rs /build/src/moved.rs\n")
        (target/".fingerprint/webagent-v3-00aa11bb").mkdir(parents=True);(target/".fingerprint/webagent-v3-00aa11bb/bin-webagent-v3").write_text("f")
        (target/"incremental/webagent_v3-3x9q").mkdir(parents=True);(target/"incremental/webagent_v3-3x9q/s").write_text("i")
        return previous,blob,job
    def test_a_split_release_seeds_and_drops_units_of_moved_sources(self):
        """12-20 root-split-1 compiled cold: moved inputs and member-only manifest changes now seed; units whose
        sources are gone lose dep-info, fingerprint and incremental state, so attestation sees no orphan."""
        previous,blob,job=self.split_release()
        self.assertTrue(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
        seed=self.job["cargo_cache_seed"];target=job/"output/target/debug"
        self.assertEqual((seed["job_id"],seed["decision"],seed["stale_units_removed"]),(previous,"changed_rust_inputs",1))
        self.assertFalse((target/"deps/webagent_v3-00aa11bb.d").exists());self.assertFalse((target/".fingerprint/webagent-v3-00aa11bb").exists())
        self.assertFalse((target/"incremental/webagent_v3-3x9q").exists())
        self.assertTrue((target/"deps/fixture.d").exists());self.assertEqual((target/"deps/dependency.rlib").read_bytes(),b"compatible dependency objects")
        self.assertNotIn("v3/src/moved.rs",{self.worker.local_dependency(n)for n in self.worker.compiler_dependencies(job/"output/target")})
    def test_a_third_party_change_still_refuses_the_seed(self):
        previous,blob,job=self.split_release(serde="1.0.1")
        self.assertFalse(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
        self.assertIn({"job_id":previous,"reason":"third_party_dependencies_differ"},self.job["cargo_cache_rejections"])
    def test_identical_inputs_restore_mtimes_so_workspace_objects_stay_fresh(self):
        previous,blob,job,old,_=self.changed_seed({},status="failed")
        self.assertTrue(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
        self.assertEqual(self.job["cargo_cache_seed"]["decision"],"identical_rust_inputs");self.assertEqual(self.job["cargo_cache_seed"]["files_newer"],0)
        self.assertEqual((job/"source/v3/src/main.rs").stat().st_mtime_ns,old)
    def test_incremental_is_limited_to_dev_engine_phases(self):
        """Every phase sharing a dev job's target agrees; shared, component, plugin and stable builds stay reproducible."""
        dev={"cargo_incremental":True};stable={"cargo_incremental":False}
        for profile in ("engine:rust1.90:compile_test","engine:rust1.90:test","engine:rust1.90:release","engine:rust1.90:focused-v2:x"):
            self.assertEqual((module.Executor.incremental(dev,profile),module.Executor.incremental(stable,profile)),("1","0"))
        for profile in ("compiled-dependencies:rust1.90:stub-v1","plugin:rust1.90:engine-x","cargo-dependencies:rust1.90:fetch-v1"):
            self.assertEqual(module.Executor.incremental(dev,profile),"0")
        self.assertEqual(module.Executor.incremental({},"engine:rust1.90:check"),"0")
        self.assertIn("incremental-dev-v1",self.worker.compiler_recipe())
    def test_dev_release_keeps_root_incremental_state_and_stable_still_cleans(self):
        live=module.Executor.live_recipe
        self.assertEqual(live(),live(False,False));self.assertIn("cargo clean --release --package webagent-v3",live()[-1])
        self.assertNotIn("cargo clean",live(False,True)[-1]);self.assertIn("--release",live(False,True)[-1])
        self.assertIn("cargo clean --profile stable --package webagent-v3",live(True,True)[-1])
    def test_seed_copies_incremental_state_or_drops_it_when_disk_is_short(self):
        import collections
        previous,blob,job,_,_=self.changed_seed({"v3/src/main.rs":"fn main(){2;}"})
        state=self.root/"execution"/previous/"output/target/debug/incremental/webagent_v3-1/s-1";state.mkdir(parents=True);(state/"query-cache.bin").write_bytes(b"x"*4096)
        nested=self.root/"execution"/previous/"output/target/debug/deps/incremental";nested.mkdir();(nested/"keep").write_bytes(b"not rustc state")
        self.assertTrue(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
        self.assertTrue((job/"output/target/debug/incremental/webagent_v3-1/s-1/query-cache.bin").is_file())
        self.assertEqual((self.job["cargo_cache_seed"]["incremental"],self.job["cargo_cache_seed"]["incremental_bytes"]),("copied",4096))
        usage=collections.namedtuple("usage","total used free")
        for seeded in (False,True):
            self.job={"job_id":str(uuid.uuid4())};output=self.root/uuid.uuid4().hex/"output";output.mkdir(parents=True)
            fixtures.host.release.extract(output.parent/"source",blob,fixtures.host.context_digest)
            size=sum(p.stat().st_size for p in (self.root/"execution"/previous/"output/target").rglob("*")if p.is_file())
            with unittest.mock.patch.object(module.shutil,"disk_usage",return_value=usage(0,0,5*1024**3+size-4096+(0 if seeded else -1))):
                self.assertEqual(self.worker.seed_cargo_cache(self.job,blob,output),seeded)
            if seeded:
                self.assertEqual(self.job["cargo_cache_seed"]["incremental"],"dropped_insufficient_disk")
                self.assertFalse((output/"target/debug/incremental").exists());self.assertTrue((output/"target/debug/deps/incremental/keep").is_file())
    def test_identical_inputs_never_seed_across_release_modes(self):
        previous,blob,job,_,_=self.changed_seed({},status="completed")
        self.job["release_mode"]="stable"
        self.assertFalse(self.worker.seed_cargo_cache(self.job,blob,job/"output"))
    def execution(self,status,mtime,lock="locked",**receipt):
        """A fake execution with source, target and artifacts; returns its job id."""
        import json,os
        name=str(uuid.uuid4());folder=self.root/"execution"/name
        (folder/"source/v3").mkdir(parents=True);(folder/"source/v3/Cargo.toml").write_text("fixture");(folder/"source/v3/Cargo.lock").write_text(lock)
        (folder/"output/target/debug").mkdir(parents=True);(folder/"output/target/debug/object.rlib").write_bytes(b"o"*100)
        (folder/"output/artifacts").mkdir();(folder/"output/artifacts/webagent-v3").write_bytes(b"verified")
        (self.root/(name+".json")).write_text(json.dumps({"job_id":name,"status":status,"compiler_recipe":self.worker.compiler_recipe(),**receipt}))
        os.utime(folder,(mtime,mtime));return name
    def test_prune_keeps_only_targets_that_can_still_seed(self):
        """Newest completed per key, non-terminal, pinned and current jobs keep targets."""
        import os
        old=self.execution("completed",100);newest=self.execution("completed",200);failed_old=self.execution("failed",150)
        cancelled=self.execution("cancelled",300);stable=self.execution("completed",120,release_mode="stable")
        other_lock=self.execution("completed",110,lock="different")
        stale_recipe=self.execution("completed",400,compiler_recipe="old-recipe")
        running=self.execution("running",50);interrupted=self.execution("interrupted",60);uncertain=self.execution("uncertain",70)
        pinned=self.root/"execution"/module.PINNED_EXECUTION;(pinned/"output/target").mkdir(parents=True)
        (self.root/(module.PINNED_EXECUTION+".json")).write_text(__import__("json").dumps({"job_id":module.PINNED_EXECUTION,"status":"failed"}))
        current={"job_id":self.execution("completed",10)}
        record=self.worker.prune_execution_targets(current)
        removed={item["job_id"]for item in record["removed"]}
        self.assertEqual(removed,{old,failed_old,cancelled,stale_recipe})
        self.assertEqual(sum(item["bytes"]for item in record["removed"]),400);self.assertEqual(current["execution_target_prune"],record)
        self.assertEqual(set(record["kept_seeds"]),{newest,stable,other_lock})
        for name in [newest,stable,other_lock,running,interrupted,uncertain,current["job_id"],module.PINNED_EXECUTION]:
            self.assertTrue((self.root/"execution"/name/"output/target").is_dir(),name)
        for name in removed:
            folder=self.root/"execution"/name
            self.assertFalse((folder/"output/target").exists());self.assertTrue((folder/"source/v3/Cargo.lock").is_file())
        for name in [running,interrupted,uncertain,current["job_id"]]:self.assertTrue((self.root/"execution"/name/"output/artifacts/webagent-v3").is_file())
        self.assertTrue((self.artifacts/"webagent-v3").is_file())
    def test_artifact_hashes_bind_every_file_and_refuse_links(self):
        import hashlib
        folder=self.root/"hashes";(folder/"a/b").mkdir(parents=True)
        files={"a/b/%d"%n:b"x"*n for n in range(40)}
        for name,body in files.items():(folder/name).write_bytes(body)
        self.assertEqual(module.Executor.artifact_hashes(folder),{name:hashlib.sha256(body).hexdigest()for name,body in files.items()})
        (folder/"link").symlink_to("a/b/1")
        with self.assertRaisesRegex(ValueError,"symlink"):module.Executor.artifact_hashes(folder)
    def test_prune_also_keeps_the_newest_target_that_can_seed(self):
        """12-20 (aba506b0, 8dda906c started cold): the newest completed target could not seed (a publication rebase
        rewrote its candidate), and keeping only it deleted the last target that could."""
        rebased=self.execution("completed",300);seedable=self.execution("completed",200);older=self.execution("completed",100)
        self.worker.seedable_execution=lambda name,execution:name!=rebased
        record=self.worker.prune_execution_targets({"job_id":self.execution("completed",10)})
        self.assertEqual(set(record["kept_seeds"]),{rebased,seedable})
        self.assertEqual({item["job_id"]for item in record["removed"]},{older})
        # When the newest can seed, it alone is kept, as before.
        self.worker.seedable_execution=lambda name,execution:True
        self.assertEqual(set(self.worker.prune_execution_targets({"job_id":str(uuid.uuid4())})["kept_seeds"]),{rebased})
    def engine_receipt(self,name,mtime,recipe=None):
        import json,os
        path=self.root/"engine-artifacts"/(name+".json")
        path.write_text(json.dumps({"recipe":recipe or self.worker.compiler_recipe(),"job_id":name,"artifacts":{},"rust_inputs":{},"compiled_inputs":{}}));os.utime(path,(mtime,mtime));return path
    def test_prune_removes_artifacts_no_selectable_receipt_references(self):
        """Selectable receipts, protected jobs and packaging-resume sources keep artifacts; stale receipts go first."""
        import json,os
        for path in (self.root/"engine-artifacts").glob("*.json"):path.unlink()
        selected=self.execution("completed",100);old_recipe=self.execution("completed",90);unreferenced=self.execution("failed",80)
        resumable=self.execution("failed",500,operation="build_deploy",compiler_checkpoint={"recipe":"r"})
        old_resumable=self.execution("failed",20,operation="build_deploy",compiler_checkpoint={"recipe":"r"})
        source=self.execution("failed",10);running=self.execution("running",5,packaging_resume={"source_job_id":source})
        for name in (selected,old_recipe,unreferenced,resumable,old_resumable,source):
            (self.root/"execution"/name/"verified.json").write_text("{}")
            (self.root/"execution"/name/"output/cargo/registry").mkdir(parents=True);(self.root/"execution"/name/"output/cargo/registry/x.crate").write_bytes(b"c"*10)
            (self.root/"execution"/name/"output/previous-cargo-1").mkdir()
        (self.root/"execution"/running/"output/cargo").mkdir();(self.root/"execution"/running/"output/cargo/keep").write_bytes(b"in use")
        for name,mtime in ((selected,100),(old_recipe,90),(unreferenced,80),(resumable,500),(old_resumable,20),(source,10),(running,5)):os.utime(self.root/"execution"/name,(mtime,mtime))
        self.engine_receipt(selected,1000);stale=self.engine_receipt(old_recipe,1001,recipe="old-recipe")
        dangling=self.engine_receipt(str(uuid.uuid4()),1002)
        record=self.worker.prune_execution_targets({"job_id":str(uuid.uuid4())})
        removed={item["job_id"]for item in record["artifacts_removed"]}
        self.assertEqual(removed,{old_recipe,unreferenced,old_resumable})
        self.assertEqual(record["receipts_removed"],2);self.assertFalse(stale.exists());self.assertFalse(dangling.exists())
        self.assertTrue((self.root/"engine-artifacts"/(selected+".json")).is_file())
        for name in (selected,resumable,source,running):self.assertTrue((self.root/"execution"/name/"output/artifacts/webagent-v3").is_file(),name)
        for name in removed:
            self.assertFalse((self.root/"execution"/name/"output/artifacts").exists());self.assertFalse((self.root/"execution"/name/"verified.json").exists())
        for name in (selected,old_recipe,resumable,source):
            self.assertFalse((self.root/"execution"/name/"output/cargo").exists());self.assertFalse((self.root/"execution"/name/"output/previous-cargo-1").exists())
        self.assertTrue((self.root/"execution"/running/"output/cargo/keep").is_file())
        self.assertEqual(record["scratch_bytes"],60)
    def test_prune_keeps_only_the_64_receipts_cached_engine_scans(self):
        for path in (self.root/"engine-artifacts").glob("*.json"):path.unlink()
        names=[self.execution("completed",100+i)for i in range(66)]
        for i,name in enumerate(names):self.engine_receipt(name,1000+i)
        record=self.worker.prune_execution_targets({"job_id":str(uuid.uuid4())})
        self.assertEqual({item["job_id"]for item in record["artifacts_removed"]},set(names[:2]))
        self.assertEqual(len(list((self.root/"engine-artifacts").glob("*.json"))),64)
    def test_cached_engine_skips_a_receipt_whose_artifacts_were_removed(self):
        import shutil
        shutil.rmtree(self.artifacts)
        self.assertIsNone(self.worker.cached_engine(self.blob,self.output()))
        self.artifacts.mkdir();(self.artifacts/"webagent-v3").write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError,"changed"):self.worker.cached_engine(self.blob,self.output())
    def test_prune_refuses_symlinks_and_never_follows_them(self):
        import shutil
        newest=self.execution("completed",200);victim=self.execution("completed",100)
        outside=self.root/"outside";outside.mkdir();(outside/"keep").write_text("not broker data")
        target=self.root/"execution"/victim/"output/target";shutil.rmtree(target);target.symlink_to(outside)
        linked=self.execution("failed",50);folder=self.root/"execution"/linked;moved=self.root/"moved";folder.rename(moved);folder.symlink_to(moved)
        record=self.worker.prune_execution_targets({"job_id":str(uuid.uuid4())})
        self.assertEqual(set(record["refused"]),{victim,linked});self.assertEqual(record["removed"],[])
        self.assertEqual((outside/"keep").read_text(),"not broker data");self.assertTrue((moved/"output/target/debug/object.rlib").is_file())
    def test_prune_runs_under_the_seed_lock_and_never_fails_the_build(self):
        import contextlib
        taken=[]
        @contextlib.contextmanager
        def lock(key):taken.append(key);yield
        self.worker.runner=types.SimpleNamespace(plugin_build_lock=lock,compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        self.execution("failed",100)
        with unittest.mock.patch.object(module.shutil,"rmtree",side_effect=OSError("busy")):
            record=self.worker.prune_execution_targets({"job_id":str(uuid.uuid4())})
        self.assertEqual(taken,["execution-targets"]);self.assertIn("OSError",record["error"])
    def test_runtime_roles_package_only_declared_artifacts_and_stream_to_disk(self):
        """Loop contexts exclude API registry and retained tests; API keeps its required closure."""
        import tarfile
        dockerfile=(Path(__file__).parents[1]/"Dockerfile").read_text()
        blob=fixtures.context(extra={**self.extra,"v3/Dockerfile":dockerfile})
        for name in ("core-inputs.txt",*module.BINARIES):
            (self.artifacts/name).write_bytes(b"verified output")
        folder=self.artifacts/"modules";folder.mkdir();(folder/"descriptor.json").write_bytes(b"verified module")
        compiler=self.artifacts/"compiler";compiler.mkdir()
        for name in ("mold","copyright","LICENSE.gz"):(compiler/name).write_bytes(b"verified compiler support")
        for role in ("api","loop"):
            path=self.root/(role+".tar")
            self.assertEqual(self.worker.package(blob,self.artifacts,fixtures.host.Runner.execution_entries,role,path),path)
            with tarfile.open(path)as archive:
                names={name.removeprefix("scheduler-out/")for name in archive.getnames()if name.startswith("scheduler-out/")}
                recipe=archive.extractfile("v3/Dockerfile").read().decode()
                self.assertIn("FROM scratch AS tested_builder"if role=="loop"else"FROM "+module.RUST+" AS tested_builder",recipe)
            self.assertNotIn("tests/webagent_v3-0123456789abcdef",names)
            if role=="loop":self.assertEqual(names,{"webagent-v3","core-inputs.txt","webagent-context-service","webagent-background-service","webagent-boot-service","webagent-assets-service","webagent-capability-service","webagent-provider-service"})
            else:
                self.assertIn("optimization-cargo/registry/cache",names);self.assertIn("modules/descriptor.json",names)
                self.assertTrue({"compiler/mold","compiler/copyright","compiler/LICENSE.gz"}<=names)
    def test_runtime_python_copy_normalization_keeps_private_archive_modes(self):
        import io,tarfile
        dockerfile=(Path(__file__).parents[1]/"Dockerfile").read_text()
        files=fixtures.host.Runner.execution_entries(self.blob)
        files["v3/Dockerfile"]=(0o644,dockerfile.encode())
        files["v3/sandbox.py"]=(0o700,b"pass\n")
        blob=fixtures.host.release.archive(files,fixtures.host.context_digest);before=hashlib.sha256(blob).hexdigest()
        output=self.worker.package(blob,self.artifacts,fixtures.host.Runner.execution_entries)
        with tarfile.open(fileobj=io.BytesIO(output))as archive:
            text=archive.extractfile("v3/Dockerfile").read().decode()
            self.assertIn("COPY --chmod=0755 v3/sandbox.py /opt/v3/",text)
            self.assertEqual(archive.getmember("v3/sandbox.py").mode,0o700)
            self.assertEqual(archive.extractfile("v3/sandbox.py").read(),b"pass\n")
        self.assertEqual(hashlib.sha256(blob).hexdigest(),before)
        self.assertEqual(module.Executor.runtime_python_modes(text),text)
    def test_unknown_runtime_python_copy_contract_fails_closed(self):
        for text in ("COPY v3/sandbox.py /other/", "COPY --chmod=0777 v3/sandbox.py v3/promote.py /opt/v3/"):
            with self.assertRaisesRegex(ValueError,"COPY contract"):module.Executor.runtime_python_modes(text)
    def test_transitional_worker_copy_form_is_still_normalized(self):
        old="COPY v3/worker.py v3/sandbox.py v3/promote.py /opt/v3/"
        self.assertEqual(module.Executor.runtime_python_modes(old),old.replace("COPY ","COPY --chmod=0755 ",1))

    def test_exact_suite_proof_reuses_tests_but_changed_fixture_runs_them(self):
        from unittest.mock import patch
        stable=self.artifacts/"stable";stable.mkdir()
        for name in ("smoke.json","mode-equivalence.json","linker-proof.json"):(stable/name).write_text("{}")
        self.worker.runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in
            ("execution_entries","execution_application_blob","execution_source_digest","execution_source_digest_blob")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        hashes=self.worker.artifact_hashes(self.artifacts)
        self.worker.retain_engine(self.job,self.blob,{"src/main.rs","config/embedded.json"},hashes,"test result: ok. 2 passed; 0 failed\n")
        for candidate,reuse in [(self.blob,True),(self.candidate({"v3/config/runtime-fixture.json":"changed"}),False)]:
            job={"job_id":str(uuid.uuid4())}
            with patch.object(self.worker,"validate_compiler_recipe",return_value=False),patch.object(self.worker,"phase",return_value="test result: ok. 2 passed; 0 failed\n")as phase:
                artifacts,log=self.worker.engine(job,candidate,lambda p,b:fixtures.host.release.extract(p,b,fixtures.host.context_digest),fixtures.host.context_digest)
            self.assertEqual(phase.call_count,0 if reuse else 2)
            self.assertEqual("test_reuse"in job,reuse)
            self.assertEqual(self.worker.artifact_hashes(artifacts),hashes)

    def test_a_replay_without_ripgrep_resumes_but_is_tested_again_by_the_next_job(self):
        from unittest.mock import patch
        stable=self.artifacts/"stable";stable.mkdir()
        for name in ("smoke.json","mode-equivalence.json","linker-proof.json"):(stable/name).write_text("{}")
        self.worker.runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in
            ("execution_entries","execution_application_blob","execution_source_digest","execution_source_digest_blob")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        passed="test result: ok. 2 passed; 0 failed\n"
        self.worker.retain_engine(self.job,self.blob,{"src/main.rs","config/embedded.json"},self.worker.artifact_hashes(self.artifacts),passed)
        blob=self.candidate({"v3/config/runtime-fixture.json":"changed"})
        def run(job,missing):
            def phase(job,*args,**kwargs):
                if missing:job["test_rg_missing"]=True
                return passed
            with patch.object(self.worker,"validate_compiler_recipe",return_value=False),patch.object(self.worker,"phase",side_effect=phase)as calls:
                self.worker.engine(job,blob,lambda p,b:fixtures.host.release.extract(p,b,fixtures.host.context_digest),lambda data:fixtures.host.context_digest(data)[0])
            return calls.call_count
        first={"job_id":str(uuid.uuid4())}
        self.assertEqual(run(first,True),2);self.assertEqual(run(first,True),0)  # the same job resumes from its receipt
        self.assertEqual(run({"job_id":str(uuid.uuid4())},False),2)              # the next one tests again, now in full
        self.assertEqual(run({"job_id":str(uuid.uuid4())},False),0)              # and that pass is reused
    def test_deferred_replay_writes_the_receipt_only_when_joined(self):
        from unittest.mock import patch
        import threading
        stable=self.artifacts/"stable";stable.mkdir()
        for name in ("smoke.json","mode-equivalence.json","linker-proof.json"):(stable/name).write_text("{}")
        self.worker.runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in
            ("execution_entries","execution_application_blob","execution_source_digest","execution_source_digest_blob")},compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},job_context=threading.local())
        hashes=self.worker.artifact_hashes(self.artifacts)
        self.worker.retain_engine(self.job,self.blob,{"src/main.rs","config/embedded.json"},hashes,"test result: ok. 2 passed; 0 failed\n")
        candidate=self.candidate({"v3/config/runtime-fixture.json":"changed"});job={"job_id":str(uuid.uuid4())}
        release=threading.Event()
        def phase(*args,**kwargs):
            release.wait(5);return "test result: ok. 2 passed; 0 failed\n"
        with patch.object(self.worker,"validate_compiler_recipe",return_value=False),patch.object(self.worker,"phase",side_effect=phase):
            artifacts,tests=self.worker.engine(job,candidate,lambda p,b:fixtures.host.release.extract(p,b,fixtures.host.context_digest),fixtures.host.context_digest,defer_tests=True)
            verified=self.root/"execution"/job["job_id"]/"verified.json"
            self.assertFalse(verified.exists());self.assertEqual(self.worker.artifact_hashes(artifacts),hashes)
            release.set();self.assertIn("2 passed",tests.result())
        self.assertTrue(verified.exists());self.assertIn("suite_counts",job)

    def test_registry_or_test_tampering_is_rejected(self):
        """Validate every packaged artifact rather than just the main executable."""
        (self.artifacts/"optimization-cargo/registry/cache").write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError,"Cached compiler output changed"):self.worker.cached_engine(self.blob,self.output())
    def test_kept_output_is_checked_and_copied_outside_this_process(self):
        """The hashes and the copy never run in the broker's own process, where other threads slow every file down."""
        output=self.output();here=AssertionError("ran in the broker process")
        with unittest.mock.patch.object(module.Executor,"artifact_hashes",side_effect=here),unittest.mock.patch.object(module.Executor,"test_manifest",side_effect=here), \
             unittest.mock.patch.object(module.shutil,"copytree",side_effect=here):cached=self.worker.cached_engine(self.blob,output)
        self.assertEqual(cached[0],output/"artifacts")
        self.assertEqual(self.worker.artifact_hashes(cached[0]),self.worker.artifact_hashes(self.artifacts))
    def test_added_removed_or_linked_kept_files_are_refused(self):
        extra=self.artifacts/"extra";extra.write_bytes(b"added")
        with self.assertRaisesRegex(ValueError,"Cached compiler output changed"):self.worker.cached_engine(self.blob,self.output())
        extra.unlink();extra.symlink_to(self.artifacts/"webagent-v3")
        with self.assertRaisesRegex(ValueError,"Artifact symlink"):self.worker.cached_engine(self.blob,self.output())
        extra.unlink();(self.artifacts/"webagent-v3").unlink()
        with self.assertRaisesRegex(ValueError,"Cached compiler output changed"):self.worker.cached_engine(self.blob,self.output())
    def test_an_outdated_test_manifest_is_not_reused_and_not_an_error(self):
        (self.artifacts/"test-manifest.json").write_text('{"schema_version":0}')
        self.worker.retain_engine(self.job,self.blob,{"/build/src/main.rs","/build/config/embedded.json"},self.worker.artifact_hashes(self.artifacts))
        output=self.output();self.assertIsNone(self.worker.cached_engine(self.blob,output));self.assertFalse((output/"artifacts").exists())
    def test_a_failed_killed_or_stuck_helper_means_no_reuse(self):
        """Each helper leaves a partial copy first: it must be gone, and the release compiles itself (None)."""
        partial="import json,os,signal,sys,time;os.mkdir(json.load(sys.stdin)['destination']);"
        copied="print(json.dumps({'result':'copied'}));sys.stdout.flush();"
        for name,program in {"failed":partial+"sys.exit(3)","killed":partial+"os.kill(os.getpid(),signal.SIGKILL)",
                "answered then killed":partial+copied+"os.kill(os.getpid(),signal.SIGKILL)","no answer":partial,"nonsense":partial+"print('[1]')",
                "copied nothing":copied.replace("print","import json,sys;print",1),"stuck":partial+"time.sleep(60)"}.items():
            with self.subTest(name):
                output=self.output()
                with unittest.mock.patch.object(self.worker,"kept_output_argv",return_value=[module.sys.executable,"-I","-c",program]), \
                     unittest.mock.patch.object(self.worker,"KEPT_OUTPUT_SECONDS",2 if name=="stuck"else 60),unittest.mock.patch.object(module.sys,"stderr"):
                    self.assertIsNone(self.worker.cached_engine(self.blob,output))
                self.assertFalse((output/"artifacts").exists())



class FeatureProfileTests(unittest.TestCase):
    def test_allowlist_keeps_default_commands_and_rejects_arbitrary_args(self):
        self.assertEqual(module.check_argv("check"),["cargo","check","--locked","--offline","--tests"])
        self.assertEqual(module.check_argv("test"),["cargo","test","--locked","--offline","--no-run"])
        self.assertEqual(module.check_argv("check","live"),["cargo","check","--locked","--offline","--tests","--no-default-features","--features","live-context"])
        self.assertNotIn("--tests",module.check_argv("check","core"))   # the release's own core-features command
        for bad in ["all","--all-features",{},[],True]:
            with self.assertRaisesRegex(ValueError,"Unsupported"):module.check_profile(bad)
        with self.assertRaisesRegex(ValueError,"only to compile"):module.check_argv("test","live")
        # #264: the release's core-features check (no administrator) is checkable before finish.
        self.assertIn("linked-context,stable-abilities",module.check_argv("check","core"))
        # light builds the deployed dev features (live_recipe), unoptimised; it is no combined part.
        light=module.check_argv("check","light")
        self.assertEqual(light[:2],["cargo","build"]);self.assertNotIn("--release",light)
        # The same profile and features as a fast release's own compile.
        recipe=module.Executor.live_recipe(False,True,boundaries=True,light=True)[2]
        self.assertIn(shlex.join(light[light.index("--no-default-features"):]),recipe);self.assertIn(shlex.join(module.LIGHT_PROFILE_ARGS),recipe)
        self.assertNotIn("--release",recipe)
        self.assertNotIn("compile:light",module.COMPILE_PARTS)
    def test_executor_passes_fixed_profile_to_admitted_compiler_phase(self):
        from unittest.mock import patch
        for profile in [None,"default","live","core","light"]:
            with tempfile.TemporaryDirectory()as directory:
                runner=types.SimpleNamespace(execution_application_blob=lambda b:b,execution_source_digest=lambda p:"fixed")
                worker=module.Executor(runner,None,{"state_root":directory});job={"job_id":str(uuid.uuid4()),"feature_profile":profile}
                def extract(source,blob):source.mkdir();(source/"v3").mkdir()
                with patch.object(worker,"verification_binding",return_value={}),patch.object(worker,"cached_check_result",return_value=("fixture",None)),patch.object(worker,"record_check_result"),patch.object(worker,"dependencies",return_value="dependencies checked"),patch.object(worker,"phase",return_value="checked")as phase:
                    worker.check(job,b"snapshot","check",30,extract)
                compile_call=phase.call_args_list[0].args
                self.assertEqual(compile_call[5],module.check_argv("check",profile))
                self.assertEqual(compile_call[6],"engine:rust1.90:check"+(":live-context-v1"if profile=="live"else":core-v1"if profile=="core"else":light-v2"if profile=="light"else""))
                self.assertEqual(compile_call[1:3],("compile_test","engine"))
                self.assertEqual(profile not in("core","light"),job.get("tests_compiled",False))

class RealFeatureProfileTests(unittest.TestCase):
    @unittest.skipUnless(__import__("os").environ.get("WEBAGENT_TEST_REAL_RUST_PROFILE")=="1","Explicit pinned-toolchain fixture")
    def test_default_compiles_but_live_rejects_optional_implementation_reference(self):
        import subprocess,os
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);(root/"src").mkdir();(root/"implementation/src").mkdir(parents=True)
            (root/"Cargo.toml").write_text('[package]\nname="profile-fixture"\nversion="0.1.0"\nedition="2021"\n[workspace]\nmembers=["implementation"]\n[features]\ndefault=["dep:optional-implementation"]\nlive-context=[]\n[dependencies]\noptional-implementation={path="implementation",optional=true}\n')
            (root/"src/main.rs").write_text('fn main(){let _ = optional_implementation::value();}\n')
            (root/"implementation/Cargo.toml").write_text('[package]\nname="optional-implementation"\nversion="0.1.0"\nedition="2021"\n')
            (root/"implementation/src/lib.rs").write_text('pub fn value()->u8{1}\n')
            command=["docker","run","--rm","--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges","--memory","512m","--memory-swap","512m","--cpus","1","--pids-limit","128","--user",str(os.getuid())+":"+str(os.getgid()),"--mount","type=bind,src="+directory+",dst=/workspace","--tmpfs","/tmp:rw,size=64m","-e","CARGO_HOME=/workspace/cargo","-e","CARGO_TARGET_DIR=/workspace/target","-w","/workspace",module.RUST]
            def run(argv):return subprocess.run(command+argv,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=60)
            lock=run(["cargo","generate-lockfile","--offline"]);self.assertEqual(lock.returncode,0,lock.stdout)
            default=run(module.check_argv("check"));self.assertEqual(default.returncode,0,default.stdout)
            live=run(module.check_argv("check","live"));self.assertNotEqual(live.returncode,0)
            self.assertIn("optional_implementation",live.stdout);self.assertIn("E0433",live.stdout)


class ReplayArgvTests(unittest.TestCase):
    def test_retained_proc_macro_tests_find_the_toolchain_libstd(self):
        # Replaying a retained binary outside cargo needs the sysroot on the loader path, as cargo sets it.
        import subprocess
        argv=module.Executor.replay_argv("/bin/sh","-c",'printf %s "$LD_LIBRARY_PATH"')
        self.assertEqual(argv[3:],["/bin/sh","-c",'printf %s "$LD_LIBRARY_PATH"'])
        fake=argv[:2]+[argv[2].replace("$(rustc --print target-libdir)","/sysroot/lib/rustlib/x86_64-unknown-linux-gnu/lib")]+argv[3:]
        self.assertEqual(subprocess.run(fake,capture_output=True,text=True,env={"PATH":"/usr/bin:/bin"}).stdout,"/sysroot/lib/rustlib/x86_64-unknown-linux-gnu/lib")

class NativeBuilderPhaseTests(unittest.TestCase):
    """The real builder must provision verified bytes and test before publishing a binary."""
    def exercise(self, *, fail_tests=False, alter_registry=False, fail_proof=False):
        import json
        from unittest.mock import patch
        temp=tempfile.TemporaryDirectory();self.addCleanup(temp.cleanup)
        root=Path(temp.name);assets=root/'assets';state=root/'state';job_id=str(uuid.uuid4())
        package=assets/'releases'/job_id/'v3/abilities/Custom/fixture';(package/'src').mkdir(parents=True)
        inputs={'Cargo.toml':'[package]\nname="fixture_runner"\nversion="0.1.0"\nedition="2021"\n','Cargo.lock':'version = 4\n','src/main.rs':'fn main() {}'}
        for name,value in inputs.items():(package/name).write_text(value)
        (package/'plugin.json').write_text(json.dumps({'id':'fixture','dispatch':'isolated','runtime':'executable','entrypoint':'fixture_runner','build':{'toolchain':'rust-1.99','inputs':list(inputs),'dependencies':[],'flags':[],'assets':[]}}))
        phases=[];runner=fixtures.host.Runner();runner.resources=types.SimpleNamespace(enabled=True);runner.job_context=types.SimpleNamespace(job={'job_id':job_id})
        def provision(cache):
            registry=cache/'cargo/registry';registry.mkdir(parents=True);(registry/'crate').write_bytes(b'verified crate')
            phases.append('provision');return {'hashes':module.Executor.artifact_hashes(registry)}
        def phase(job, phase, kind, source, cache, argv, profile, timeout):
            self.assertEqual(job['job_id'],job_id);phases.append(phase)
            if phase=='engine_metadata':
                self.assertEqual(kind,'dependency');self.assertEqual(argv[:3],['readelf','-p','.comment'])
                return 'GNU ld fixture'if fail_proof else '  [ 0] mold 1.10.1 (compatible with GNU ld)'
            self.assertEqual(kind,'plugin');self.assertIn('--locked',argv);self.assertIn('--offline',argv)
            if phase=='plugin_test' and fail_tests:raise ValueError('native test failed')
            if phase=='plugin_compile':
                binary=cache/'target/release/fixture_runner';binary.parent.mkdir(parents=True);binary.write_bytes(b'tested executable')
                if alter_registry:(cache/'cargo/registry/crate').write_bytes(b'altered crate')
        runner.executor=types.SimpleNamespace(compiler_recipe=lambda:"fixture-mold-image",plugin_compiler_recipe=lambda:"fixture-mold-image",dependencies=lambda job,source,cache,**kw:provision(cache),phase=phase,artifact_hashes=module.Executor.artifact_hashes)
        with patch.object(fixtures.host,'ASSET_ROOT',assets),patch.object(fixtures.host,'STATE',state):
            if fail_tests or alter_registry or fail_proof:
                with self.assertRaisesRegex(ValueError,'native test failed' if fail_tests else 'lacks Mold'if fail_proof else 'changed verified dependency'):
                    runner.build_ability_artifacts(job_id)
                self.assertEqual(list((assets/'artifacts').glob('*/fixture_runner')) if (assets/'artifacts').exists() else [],[])
            else:
                result=runner.build_ability_artifacts(job_id);self.assertEqual(len(result),1);self.assertFalse(result[0]['reused'])
        return phases
    def test_verified_registry_and_complete_tests_precede_native_compile(self):
        self.assertEqual(self.exercise(),['provision','plugin_test','plugin_compile','engine_metadata'])
    def test_native_test_failure_never_publishes_an_artifact(self):
        self.assertEqual(self.exercise(fail_tests=True),['provision','plugin_test'])
    def test_compiler_registry_mutation_never_publishes_an_artifact(self):
        self.assertEqual(self.exercise(alter_registry=True),['provision','plugin_test','plugin_compile','engine_metadata'])
    def test_new_native_gnu_linker_comment_never_publishes(self):
        self.assertEqual(self.exercise(fail_proof=True),['provision','plugin_test','plugin_compile','engine_metadata'])


class FrozenSourcePermissionsTests(unittest.TestCase):
    """Permission normalization applies to approved copies, never private inspection artifacts."""
    def test_private_authoring_modes_become_read_only_container_readable_copies(self):
        import stat
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);source=root/'v3/ui/file.js';source.parent.mkdir(parents=True);source.write_bytes(b'approved source');source.chmod(0o600)
            gate=root/'v3/data/config/gates/fixture.json';gate.parent.mkdir(parents=True);gate.write_text('{}');gate.chmod(0o660)
            executable=root/'v3/ui/run';executable.write_bytes(b'fixture executable');executable.chmod(0o755)
            before=fixtures.host.release.asset_source_digest(root)
            fixtures.host.Runner().readable_assets(root)
            self.assertEqual(stat.S_IMODE(source.stat().st_mode),0o444);self.assertEqual(stat.S_IMODE(gate.stat().st_mode),0o444);self.assertEqual(stat.S_IMODE(executable.stat().st_mode),0o555)
            self.assertEqual(source.read_bytes(),b'approved source');self.assertEqual(fixtures.host.release.asset_source_digest(root),before)
    def test_inspection_data_is_rejected_before_any_permissions_change(self):
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);source=root/'source';source.write_text('source');source.chmod(0o600)
            private=root/'v3/data/user_data/admin/private.db';private.parent.mkdir(parents=True);private.write_bytes(b'inspection fixture');private.chmod(0o600)
            with self.assertRaisesRegex(PermissionError,'Private inspection'):
                fixtures.host.Runner().readable_assets(root)
            self.assertEqual(source.stat().st_mode&0o777,0o600);self.assertEqual(private.stat().st_mode&0o777,0o600)
    def test_symlink_is_rejected_before_any_permissions_change(self):
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);source=root/'source';source.write_text('source');source.chmod(0o600);(root/'escape').symlink_to('/etc')
            with self.assertRaisesRegex(PermissionError,'symlink'):
                fixtures.host.Runner().readable_assets(root)
            self.assertEqual(source.stat().st_mode&0o777,0o600)


class PublishedRuntimeMountTests(unittest.TestCase):
    def test_runtime_mounts_use_verified_readable_publication_not_private_task(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as temporary:
            base=Path(temporary);private=base/'private/release';private.mkdir(parents=True,mode=0o700)
            assets=base/'assets';job_id=str(uuid.uuid4());published=assets/'releases'/job_id
            runner=fixtures.host.Runner();runner.job_context=types.SimpleNamespace(job={'job_id':job_id,'release_root':str(private),'inputs_sha256':'a'*64})
            with patch.object(fixtures.host,'ASSET_ROOT',assets),patch.object(fixtures.host.release,'verify_publication') as verify:
                self.assertEqual(runner.published_runtime_source(private),published)
                verify.assert_called_once_with(published,job_id,'a'*64)
            self.assertEqual(private.stat().st_mode&0o777,0o700)
    def test_runtime_mount_rejects_wrong_source_and_unverified_publication(self):
        from unittest.mock import patch
        runner=fixtures.host.Runner();runner.job_context=types.SimpleNamespace(job={'job_id':str(uuid.uuid4()),'release_root':'/owned/release','inputs_sha256':'a'*64})
        with patch.object(fixtures.host.release,'verify_publication',side_effect=ValueError('receipt mismatch')) as verify:
            with self.assertRaisesRegex(ValueError,'Owned frozen'):runner.published_runtime_source('/other')
            verify.assert_not_called()
            with self.assertRaisesRegex(ValueError,'receipt mismatch'):runner.published_runtime_source('/owned/release')


class SharedDependencyTests(unittest.TestCase):
    """Downloads may cross source generations; compiled/test evidence must not follow them."""
    def setUp(self):
        import contextlib
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup);self.root=Path(self.temp.name)
        self.source=self.root/"source";self.source.mkdir();(self.source/"Cargo.toml").write_text('[package]\nname="fixture"\nversion="0.1.0"\n')
        self.payload=b"locked crate archive";sha=hashlib.sha256(self.payload).hexdigest()
        (self.source/"Cargo.lock").write_text('version=4\n[[package]]\nname="example"\nversion="1.0.0"\nsource="registry+https://github.com/rust-lang/crates.io-index"\nchecksum="'+sha+'"\n')
        self.runner=types.SimpleNamespace(plugin_build_lock=lambda key:contextlib.nullcontext(),resource_progress=lambda job:None)
        self.worker=module.Executor(self.runner,None,{"state_root":str(self.root/"state")});self.calls=[]
        def phase(job,phase,kind,source,output,argv,profile,timeout=600,network=False):
            self.calls.append((argv,network));output.mkdir(parents=True,exist_ok=True)
            if argv[:2]==["cargo","fetch"]:
                p=output/"cargo/registry/cache/crates-io/example-1.0.0.crate";p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(self.payload)
            return "phase complete\n"
        self.worker.phase=phase
    def output(self):
        p=self.root/uuid.uuid4().hex;p.mkdir();return p
    def test_prepare_then_other_job_reuses_downloads_offline_after_source_edit(self):
        a={"job_id":str(uuid.uuid4())};self.worker.dependencies(a,self.source,self.output(),prepare=True)
        self.assertEqual(a["dependency_cache"]["decision"],"prepared")
        (self.source/"src").mkdir();(self.source/"src/main.rs").write_text("fn main(){changed()}")
        self.calls.clear();b={"job_id":str(uuid.uuid4())};self.worker.dependencies(b,self.source,self.output())
        self.assertEqual(a["dependency_cache"]["key"],b["dependency_cache"]["key"])
        self.assertEqual(b["dependency_cache"]["decision"],"hit");self.assertFalse(any(network for _,network in self.calls))
        self.assertNotIn("compiler_artifact_reuse",b)
    def early(self):
        """This thread's work as host._start_early marks it; no pause between two requests for a place."""
        import threading
        from unittest.mock import patch
        class EarlyDeferred(Exception):pass
        self.runner.job_context=types.SimpleNamespace(early=True,early_stop=threading.Event(),early_wanted=threading.Event())
        self.worker.resources=types.SimpleNamespace(EarlyDeferred=EarlyDeferred)
        pause=patch.object(module,"EARLY_RETRY_SECONDS",.001);pause.start();self.addCleanup(pause.stop)
        return self.runner.job_context
    def test_an_early_step_without_a_place_waits_where_it_is(self):
        # Audit of early-steps, 12-31: starting the build again for each refusal left a registry copy behind every time.
        self.worker.dependencies({"job_id":"a"},self.source,self.output(),prepare=True)
        context=self.early();del self.worker.phase;tried=[]
        class Entered(RuntimeError):pass
        self.runner.compiler_runtime=lambda job:{"image":"sha256:"+"7"*64};self.worker.config.update(instance="dev",service_uid=1,service_gid=1)
        def enter(name,job,phase,*args,early,**kwargs):
            tried.append((name,early))
            if len(tried)==3:context.early_wanted.set()
            if early:raise self.worker.resources.EarlyDeferred("no place")
            raise Entered("admitted")
        self.worker.resources.enter=enter;job={"job_id":str(uuid.uuid4())};output=self.output()
        with self.assertRaisesRegex(ValueError,"admitted"):self.worker.dependencies(job,self.source,output,prepare=True)
        self.assertEqual([early for _,early in tried],[True,True,True,False],"an ordinary step once the release needs it")
        self.assertEqual(len({name for name,_ in tried}),1);self.assertEqual(list(output.glob("previous-cargo-*")),[])
        self.assertEqual([row["phase"]for row in job["phase_timings"]],["dependency"]);self.assertEqual(job["active_phases"],[])
        context.early=True;context.early_wanted.clear();context.early_stop.set()
        with self.assertRaises(self.worker.resources.EarlyDeferred):self.worker.dependencies(job,self.source,self.output(),prepare=True)
    def test_early_work_leaves_a_missing_download_to_the_release(self):
        import contextlib,threading
        context=self.early();context.early_wanted.wait=lambda wait=0:self.fetched.wait(wait)and False;self.fetched=threading.Event()
        locked=[];self.runner.plugin_build_lock=lambda key:locked.append(key)or contextlib.nullcontext()
        job={"job_id":"early"};output=self.output();done=threading.Thread(target=self.worker.dependencies,args=(job,self.source,output),kwargs={"prepare":True});done.start()
        time.sleep(.05);self.assertEqual((locked,self.calls),([],[]),"neither the lock nor the network")
        other=module.Executor(types.SimpleNamespace(plugin_build_lock=self.runner.plugin_build_lock,resource_progress=lambda job:None),None,self.worker.config);other.phase=self.worker.phase
        other.dependencies({"job_id":"release"},self.source,self.output(),prepare=True);done.join(10)
        self.assertFalse(done.is_alive());self.assertEqual(job["dependency_cache"]["decision"],"hit");self.assertEqual(sum(network for _,network in self.calls),1)
    def test_ordinary_miss_fails_before_network_or_compilation(self):
        job={"job_id":str(uuid.uuid4())}
        with self.assertRaisesRegex(ValueError,"check=dependencies"):self.worker.dependencies(job,self.source,self.output())
        self.assertEqual(self.calls,[]);self.assertEqual(job["dependency_cache"]["reason"],"no_verified_dependency_entry")
    def test_lock_manifest_and_toolchain_change_invalidate_download_key(self):
        from unittest.mock import patch
        first=self.worker.dependency_binding(self.source)
        (self.source/"Cargo.toml").write_text('[package]\nname="fixture"\nversion="0.2.0"\n')
        self.assertNotEqual(first,self.worker.dependency_binding(self.source))
        second=self.worker.dependency_binding(self.source)
        with patch.object(module,"RUST",module.RUST+"-changed"):self.assertNotEqual(second,self.worker.dependency_binding(self.source))
        (self.source/"Cargo.lock").write_text((self.source/"Cargo.lock").read_text()+"\n# changed lock\n")
        self.assertNotEqual(second,self.worker.dependency_binding(self.source))
    def test_cache_corruption_fails_closed_without_fetch(self):
        job={"job_id":str(uuid.uuid4())};self.worker.dependencies(job,self.source,self.output(),prepare=True)
        cache=self.root/"state/cargo-dependencies"/job["dependency_cache"]["key"]
        next((cache/"cargo").rglob("*.crate")).write_bytes(b"tampered")
        self.calls.clear()
        with self.assertRaisesRegex(ValueError,"cache changed"):self.worker.dependencies({},self.source,self.output())
        self.assertEqual(self.calls,[])
    def test_bad_or_missing_locked_archives_cannot_publish(self):
        self.payload=b"wrong archive"
        with self.assertRaisesRegex(ValueError,"checksum mismatch"):self.worker.dependencies({},self.source,self.output(),prepare=True)
        self.assertFalse(any((self.root/"state/cargo-dependencies").glob("*/receipt.json")))
    def test_source_symlink_and_unsupported_registry_are_rejected(self):
        (self.source/"Cargo.lock").unlink();(self.source/"Cargo.lock").symlink_to(self.source/"Cargo.toml")
        with self.assertRaisesRegex(ValueError,"symlink"):self.worker.dependency_binding(self.source)
    def test_preparation_is_atomic_after_interruption(self):
        from unittest.mock import patch
        original=self.worker.phase
        def fail(*args,**kwargs):
            result=original(*args,**kwargs)
            if args[4][0:2]!=["cargo","fetch"]:raise RuntimeError("offline validation interrupted")
            return result
        with patch.object(self.worker,"phase",side_effect=RuntimeError("fetch interrupted")):
            with self.assertRaises(RuntimeError):self.worker.dependencies({},self.source,self.output(),prepare=True)
        self.assertFalse(any((self.root/"state/cargo-dependencies").glob("*/receipt.json")))
        self.worker.dependencies({},self.source,self.output(),prepare=True)
    def test_old_private_registry_is_preserved_instead_of_certified(self):
        output=self.output();p=output/"cargo/registry/old";p.parent.mkdir(parents=True);p.write_text("unverified old scratch")
        self.worker.dependencies({},self.source,output,prepare=True)
        self.assertEqual(next(output.glob("previous-cargo-*/registry/old")).read_text(),"unverified old scratch")

    def test_parallel_compatible_preparations_fetch_once(self):
        import threading,concurrent.futures
        mutex=threading.Lock();self.runner.plugin_build_lock=lambda key:mutex
        jobs=[{"job_id":str(uuid.uuid4())}for _ in range(2)];outputs=[self.output(),self.output()]
        with concurrent.futures.ThreadPoolExecutor(max_workers=2)as pool:
            results=[pool.submit(self.worker.dependencies,job,self.source,out,prepare=True)for job,out in zip(jobs,outputs)]
            for result in results:result.result(timeout=5)
        self.assertEqual(sum(bool(network)for _,network in self.calls),1)
        self.assertEqual({j["dependency_cache"]["decision"]for j in jobs},{"prepared","hit"})

    def test_cargo_home_configuration_is_not_inherited_or_shared(self):
        output=self.output();cargo=output/"cargo";cargo.mkdir();(cargo/"config.toml").write_text("untrusted prior compiler configuration")
        self.worker.dependencies({},self.source,output,prepare=True)
        self.assertFalse((cargo/"config.toml").exists())
        self.assertEqual(next(output.glob("previous-cargo-*/config.toml")).read_text(),"untrusted prior compiler configuration")

class DependencySchedulerTests(unittest.TestCase):
    from test_scheduler_broker import SchedulerBrokerTests as base
    setUp=base.setUp
    tearDown=base.tearDown
    call=base.call
    begin=base.begin
    write=base.write
    def test_dependency_check_uses_existing_authority_without_expanding_source_claims(self):
        from unittest.mock import patch
        item=self.begin("dependency-authority-fixture")
        self.write(item,"build-service/example.py","# owned broker source\n")
        before=self.broker.scheduler.store.get(item["key"])
        self.broker.resources.enabled=True
        tree=Path(item["workspace_path"]).parent;digest=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{"action":"check","task_id":item["task_id"],"check":"dependencies", "request_id":"dependency-authority-check","expected_inputs_sha256":digest})
        job=self.broker.jobs[result["job_id"]]
        self.assertEqual(job["check_task"],"dependencies")
        self.assertEqual(self.broker.scheduler.store.get(item["key"])["scopes"],before["scopes"])
        self.assertEqual(self.broker.scheduler.job_scopes(job),set())
        self.assertTrue(self.broker.scheduler.execution_eligible(job,[{**job,"operation":"build_deploy","check_task":"check"}]))
        self.broker.resources.enabled=False
    def test_rust_checks_share_a_counted_pool_and_python_ui_checks_take_no_slot(self):
        from unittest.mock import patch
        item=self.begin("parallel-check-fixture");other=self.begin("parallel-release-fixture")
        self.broker.resources.enabled=True
        tree=Path(item["workspace_path"]).parent;digest=self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(tree))
        with patch.object(self.broker,"_start_next"):
            result=self.call("build_work",{"action":"check","task_id":item["task_id"],"check":"test","test_filter":"focused","request_id":"parallel-check-request","expected_inputs_sha256":digest})
        check=self.broker.jobs[result["job_id"]];release={"job_id":"release-job","operation":"build_deploy","ownership_id":other["key"]}
        # A check reserves no module or token: it reads a captured snapshot and writes only its own output folder.
        self.assertEqual(self.broker.scheduler.job_scopes(check),set())
        self.assertTrue(self.broker.scheduler.execution_eligible(check,[release]))
        self.assertFalse(self.broker.scheduler.execution_eligible({**release,"job_id":"second-release"},[release]))
        rust=[{"job_id":"rust-"+str(n),"operation":"check","check_task":"test"}for n in range(4)]
        with patch.dict(self.broker.scheduler.config,{"scheduler":{**self.broker.scheduler.config.get("scheduler",{}),"max_rust_checks":4}}):
            # Up to max_rust_checks Rust checks run at once, of the same task or of others.
            self.assertTrue(self.broker.scheduler.execution_eligible(check,rust[:3]+[release]))
            self.assertFalse(self.broker.scheduler.execution_eligible(check,rust))
            # Python and UI checks compile no Rust, so a full pool never holds them.
            for kind in ("python_test","ui_test"):
                self.assertTrue(self.broker.scheduler.execution_eligible({**check,"check_task":kind},rust+[release]))
        self.broker.resources.enabled=False

    def test_advisory_docs_claim_never_holds_a_release_start(self):
        # 12-21 1d3bc12a: a docs-only release queued behind a build_deploy because both held module:advisory:docs.
        docs=self.begin("docs-only-fixture");code=self.begin("docs-and-code-fixture")
        self.write(docs,"docs/same.md","# one\n");self.write(code,"docs/same.md","# two\n")
        self.write(code,"build-service/example.py","# code beside the doc\n")
        store=self.broker.scheduler.store;advisory="module:advisory:docs"
        self.assertIn(advisory,store.get(docs["key"])["scopes"]);self.assertIn(advisory,store.get(code["key"])["scopes"])
        job=lambda name,op,item:{"job_id":name,"operation":op,"ownership_id":item["key"],"user_id":item["user_id"],
                                 "workspace":item["workspace"],"ownership_epoch":store.get(item["key"])["epoch"]}
        release=job("docs-release","plugin_deploy",docs);build=job("code-release","build_deploy",code)
        self.assertNotIn(advisory,self.broker.scheduler.job_scopes(release)|self.broker.scheduler.job_scopes(build))
        # A docs-only release starts while a build_deploy that also changes a doc runs, and the other way round.
        self.assertTrue(self.broker.scheduler.execution_eligible(release,[build]))
        self.assertTrue(self.broker.scheduler.queue_eligible(release,[],self.broker.scheduler.job_scopes(build)))
        # Two releases of the SAME doc: neither holds a path claim on it, so their bytes never race at start; the
        # deploy lock orders publication, which merges each onto live three-way (test_two_tasks_editing_*).
        other=job("same-doc-release","plugin_deploy",code)
        self.assertTrue(self.broker.scheduler.execution_eligible(release,[other]))
        self.assertFalse([s for s in store.get(docs["key"])["scopes"]if s.startswith("path:docs/")])
        # Real exclusive tokens still serialize: a second build_deploy waits for the Rust build slot.
        self.assertFalse(self.broker.scheduler.execution_eligible({**build,"job_id":"second-build"},[build]))

class VerificationEvidenceTests(unittest.TestCase):
    def setUp(self):
        import json
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup);self.root=Path(self.temp.name)
        self.runner=types.SimpleNamespace(execution_entries=fixtures.host.Runner.execution_entries,resource_progress=lambda job:None,compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        self.worker=module.Executor(self.runner,None,{"state_root":str(self.root)})
        self.blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}","v3/config/fixture.json":"{}"})
        self.job={"job_id":str(uuid.uuid4()),"compiler_memory_cap":5*1024**3}
    def certificate(self,task="check",profile="default",job=None):
        import json
        job=job or self.job;binding=self.worker.verification_binding(job,self.blob,task,profile)
        key,_=self.worker.cached_check_result(binding);self.worker.record_check_result(job,binding,key,"successful verification")
        (self.root/(job["job_id"]+".json")).write_text(json.dumps({**job,"status":"completed","operation":"check"}))
        return binding,key
    def test_only_completed_matching_receipts_reuse(self):
        import json
        binding,key=self.certificate();self.assertEqual(self.worker.cached_check_result(binding)[1]["job_id"],self.job["job_id"])
        for status in ("failed","cancelled","running","interrupted","stale"):
            (self.root/(self.job["job_id"]+".json")).write_text(json.dumps({**self.job,"status":status,"operation":"check"}))
            self.assertIsNone(self.worker.cached_check_result(binding)[1])
    def test_feature_filter_cap_and_fixture_changes_do_not_reuse(self):
        binding,key=self.certificate(task="test")
        for changed in ({**binding,"feature_profile":"live"},{**binding,"test_filter":"focused"},{**binding,"compiler_memory_cap":10*1024**3}):
            self.assertIsNone(self.worker.cached_check_result(changed)[1])
        altered=fixtures.context(extra={"v3/src/main.rs":"fn main() {}","v3/config/fixture.json":"{\"changed\":true}"})
        self.assertNotEqual(binding,self.worker.verification_binding(self.job,altered,"test","default"))
    def test_corrupt_certificate_fails_closed(self):
        import json
        binding,key=self.certificate();p=self.root/"verification-certificates"/(key+".json");value=json.loads(p.read_text());value["binding"]["task"]="different";p.write_text(json.dumps(value))
        with self.assertRaisesRegex(ValueError,"binding changed"):self.worker.cached_check_result(binding)
    def test_focused_package_selection_and_root_filters_are_bounded(self):
        metadata={"packages":[{"source":None,"name":"component","manifest_path":"/build/crates/component/Cargo.toml"}]}
        plan=self.worker.focused_test_plan(["v3/crates/component/src/lib.rs","v3/src/api/auth.rs","v3/src/api/user.rs","v3/src/main.rs","v3/src/chat.rs"],metadata)
        self.assertEqual([p["test"]for p in plan if "test"in p],[r["test"]for r in module.HOST_FOCUSED_REGISTRY]);self.assertEqual(plan[-1],{"package":"component"})
        self.assertEqual(self.worker.focused_test_plan(["v3/config/settings.json"],metadata),[])
    def test_phase_failure_and_success_have_truthful_progress(self):
        from unittest.mock import patch
        args=(self.job,"test","test",self.root,self.root,["fixed"],"fixed-recipe")
        with patch.object(self.worker,"_phase_workload",return_value="ok"):
            self.assertEqual(self.worker.phase(*args),"ok")
        self.assertEqual(self.job["phase_timings"][-1]["outcome"],"completed");self.assertNotIn("active_verification",self.job)
        with patch.object(self.worker,"_phase_workload",side_effect=RuntimeError("test failed")):
            with self.assertRaises(RuntimeError):self.worker.phase(*args)
        self.assertEqual(self.job["phase_timings"][-1]["outcome"],"failed");self.assertNotIn("active_verification",self.job)
    def test_focus_failure_stops_before_required_suite_and_reports_failure(self):
        from unittest.mock import patch
        import json
        (self.root/"dependency-metadata.json").write_text("{}")
        self.job["changed_paths"]=["v3/crates/modules/models/host/provider/mod.rs"];self.runner.execution_source_digest=lambda root:"captured-fixture"
        with patch.object(self.worker,"metadata_receipt",return_value={"packages":[]}),patch.object(self.worker,"phase",side_effect=RuntimeError("behavior regression")):
            with self.assertRaisesRegex(ValueError,"behavior regression"):self.worker.focused_tests(self.job,self.root,self.root)
        proof=self.job["focused_verification"];self.assertEqual(proof["required_suite"],"workspace");self.assertEqual(proof["runs"][0]["status"],"failed")


def libtest_output(*failed):
    """Cargo output of one test binary: 400 passing lines first, then the named failures."""
    lines=["","running %d tests"%(400+len(failed))]+["test ok::t%d ... ok"%n for n in range(400)]+["test %s ... FAILED"%n for n in failed]
    if failed:
        lines+=["","failures:",""]
        for n in failed:lines+=["---- %s stdout ----"%n,"thread '%s' panicked at src/x.rs:1:1:"%n,"boom in "+n,""]
        lines+=["","failures:"]+["    "+n for n in failed]
    return "\n".join(lines+["","test result: %s. 400 passed; %d failed; 0 ignored"%("FAILED"if failed else"ok",len(failed)),""])

class FailedTestReportTests(unittest.TestCase):
    def test_passing_run_names_nothing(self):
        self.assertEqual(module.test_failure_report(libtest_output()),{})
    def test_one_failure_keeps_its_name_and_panic(self):
        report=module.test_failure_report(libtest_output("a::one"))
        self.assertEqual(report["failed_tests"],["a::one"])
        self.assertTrue(report["failure_excerpt"].startswith("---- a::one stdout ----"));self.assertIn("boom in a::one",report["failure_excerpt"])
        self.assertNotIn("test result",report["failure_excerpt"])
    def test_several_failures_are_listed_once_and_bounded(self):
        names=["m::t%02d"%n for n in range(30)]+["src/lib.rs - doc (line 3)"]
        report=module.test_failure_report(libtest_output(*names))
        self.assertEqual(report["failed_tests"],names[:module.FAILED_TESTS_LIMIT])
        self.assertLessEqual(len(report["failure_excerpt"]),module.FAILURE_EXCERPT_CHARS)
        self.assertIn("boom in src/lib.rs - doc (line 3)",report["failure_excerpt"])
        self.assertLessEqual(len(module.test_failure_report("test "+"n"*900+" ... FAILED\n")["failed_tests"][0]),module.FAILED_TEST_NAME_CHARS)
    def test_truncated_output_still_names_what_it_kept(self):
        text=libtest_output("a::one","b::two")
        self.assertEqual(module.test_failure_report(text[text.rindex("\nfailures:"):])["failed_tests"],["a::one","b::two"])
        cut=text[:text.index("boom in a::one")+4]
        self.assertEqual(module.test_failure_report(cut)["failed_tests"],["a::one","b::two"])
    def test_nocapture_output_keeps_panic_lines(self):
        # --nocapture prints no "---- name stdout ----" block; the panic and its assertion lines stay.
        text=("running 2 tests\nsetup chatter\nthread 'a::one' panicked at src/a.rs:9:5:\nassertion `left == right` failed\n  left: 1\n right: 2\n"
              "note: run with `RUST_BACKTRACE=1`\ntest a::one ... FAILED\ntest b::two ... ok\n\nfailures:\n    a::one\n\ntest result: FAILED. 1 passed; 1 failed\n")
        report=module.test_failure_report(text)
        self.assertEqual(report["failed_tests"],["a::one"])
        self.assertEqual(report["failure_excerpt"],"setup chatter\nthread 'a::one' panicked at src/a.rs:9:5:\nassertion `left == right` failed\n  left: 1\n right: 2")
        reason=module.test_failure_reason(report,text);self.assertIn(" right: 2",reason)
    def test_reason_leads_with_names_and_ends_with_the_tail(self):
        text=libtest_output("a::one");reason=module.test_failure_reason(module.test_failure_report(text),text)
        self.assertTrue(reason.startswith("failing tests: a::one\n"));self.assertTrue(reason.endswith(text[-200:]))
    def test_reason_quotes_the_panic_and_assertion_lines_cut_from_the_tail(self):
        text=("running 1 test\ntest a::one ... FAILED\n\nfailures:\n\n---- a::one stdout ----\n"
              "thread 'a::one' panicked at src/a.rs:9:5:\nassertion `left == right` failed\n  left: 1\n right: 2\n"
              "note: run with `RUST_BACKTRACE=1`\n\nfailures:\n    a::one\n\n"+"padding line\n"*400+"test result: FAILED.\n")
        reason=module.test_failure_reason(module.test_failure_report(text),text)
        self.assertTrue(reason.startswith("failing tests: a::one\nthread 'a::one' panicked at src/a.rs:9:5:\n"
                                          "assertion `left == right` failed\nleft: 1\nright: 2\n"))
        self.assertNotIn("note: run with",reason[:300]);self.assertTrue(reason.endswith(text[-200:]))
    def test_summary_counts_and_names_the_tests_that_ran(self):
        out="test a::one ... ok\ntest a::two ... FAILED\ntest a::skip ... ignored\n"
        self.assertEqual(module.test_summary(out),"Tests: 2 run, 1 passed, 1 failed: a::one, a::two\n")
        self.assertIn("matched no test",module.test_summary("running 0 tests\n"))
        self.assertIn("matched no test",module.test_summary("test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s\n"))
        many="".join("test t%d ... ok\n"%i for i in range(12))
        self.assertTrue(module.test_summary(many).endswith("(+2 more)\n"))
    def test_summary_counts_a_test_whose_output_splits_its_line(self):
        # #572 (counting_costs prints before its ok) and #621 (a panic in the test's own thread): both had passed.
        done="test result: ok. %d passed; 0 failed; 0 ignored; 0 measured; 41 filtered out; finished in 0.10s\n"
        printed="running 1 test\ntest a::counting_costs ... AUTO_PLUS_STEP_COST reads=1\nok\n\n"+done%1
        self.assertEqual("Tests: 1 run, 1 passed, 0 failed: a::counting_costs\n",module.test_summary(printed))
        panic=("running 2 tests\ntest a::reader_places ... \nthread '<unnamed>' panicked at src/a.rs:9:5:\nboom\nok\ntest a::two ... ok\n\n"+done%2)
        self.assertEqual("Tests: 2 run, 2 passed, 0 failed: a::two, a::reader_places\n",module.test_summary(panic))
        ignored="test a::x ... ignored, needs docker\ntest a::y - should panic ... ok\ntest a::z ... note\nok\n"+done%2
        self.assertEqual("Tests: 2 run, 2 passed, 0 failed: a::y, a::z\n",module.test_summary(ignored))
    def test_lint_findings_say_when_they_are_cut_and_where(self):
        # Each file's diff is bounded on its own, so a long file never hides a short one.
        out="".join("Diff in /build/src/a.rs:%d:\n"%i for i in range(401))+"Diff in /build/src/b.rs:1:\n"
        fake=types.SimpleNamespace(phase=lambda *args:out)
        with self.assertRaises(ValueError)as raised:
            module.Executor.lint(fake,{"lint_paths":["src/a.rs","src/b.rs"]},None,None,"fmt",60)
        text=str(raised.exception)
        self.assertIn("(cut: 201 more lines not shown for src/a.rs)",text)
        self.assertIn("Diff in /build/src/b.rs:1:",text)
        # Past the overall bound, the note still names every file whose lines were dropped.
        out="".join("Diff in /build/src/%s.rs:%d:\n"%(f,i)for f in"abc"for i in range(200))
        fake=types.SimpleNamespace(phase=lambda *args:out)
        with self.assertRaises(ValueError)as raised:
            module.Executor.lint(fake,{"lint_paths":["src/a.rs","src/b.rs","src/c.rs"]},None,None,"fmt",60)
        self.assertIn("(cut: 200 more lines not shown, in src/c.rs)",str(raised.exception))
    def test_fmt_write_hands_back_only_the_changed_files_it_formatted(self):
        # #180: rustfmt writes into /output (the source copy is read only); unchanged files are not handed back.
        with tempfile.TemporaryDirectory()as folder:
            app=Path(folder)/"v3";out=Path(folder)/"output";(app/"src").mkdir(parents=True);out.mkdir()
            (app/"src/a.rs").write_text("fn a(){}\n");(app/"src/b.rs").write_text("fn b() {}\n")
            seen=[]
            def phase(job,name,kind,source,output,argv,recipe,timeout):
                seen.append(argv)
                for p,text in(("src/a.rs","fn a() {}\n"),("src/b.rs","fn b() {}\n")):
                    (output/"fmt-write"/p).parent.mkdir(parents=True,exist_ok=True);(output/"fmt-write"/p).write_text(text)
                return ""
            job={"lint_paths":["src/a.rs","src/b.rs"],"fmt_write":True}
            log=module.Executor.lint(types.SimpleNamespace(phase=phase),job,app,out,"fmt",60)
            self.assertEqual(job["fmt_written"],{"src/a.rs":"fn a() {}\n"})
            self.assertIn("Formatted 1 of 2 changed Rust files: src/a.rs",log)
            self.assertEqual(seen[0][:2],["sh","-c"]);self.assertEqual(seen[0][4:],["src/a.rs","src/b.rs"])
            self.assertEqual((app/"src/a.rs").read_text(),"fn a(){}\n")
    def test_crate_packages_names_files_no_package_owns(self):
        import pathlib,tempfile
        with tempfile.TemporaryDirectory()as folder:
            root=pathlib.Path(folder)/"v3";(root/"crates/a/src").mkdir(parents=True)
            (root/"crates/a/Cargo.toml").write_text('[package]\nname="a"\n')
            skipped=[]
            self.assertEqual(module.crate_packages(root,["crates/a/src/lib.rs","loose.rs"],skipped),["a"])
            self.assertEqual(skipped,["loose.rs"])
            (root/"Cargo.toml").write_text('[workspace]\nexclude=["crates/a"]\n')
            with self.assertRaisesRegex(ValueError,"crates/a is outside the workspace; use check=check and check=test"):
                module.crate_packages(root,["crates/a/src/lib.rs"])
    def test_a_crate_check_gives_the_engine_a_mode(self):
        """#1004: a change in storage-host compiled the engine without a mode, which always fails."""
        import pathlib,tempfile
        with tempfile.TemporaryDirectory()as folder:
            root=pathlib.Path(folder)/"v3"
            for name,needs in(("store",'mid={path="../mid"}'),("mid",'e={package="webagent-engine",path="../e",default-features=false}'),("lone",""),("webagent-engine","")):
                (root/"crates"/name/"src").mkdir(parents=True);(root/"crates"/name/"Cargo.toml").write_text('[package]\nname="%s"\n[dependencies]\n%s\n'%(name,needs))
            seen=[]
            worker=types.SimpleNamespace(lint_dependencies=lambda*a:"",lint_compile=lambda job,app,out,argv,*a:seen.append([argv[n+1]for n,part in enumerate(argv)if part=="-p"]))
            for changed in("store","lone","webagent-engine"):
                module.Executor.lint(worker,{"lint_paths":["crates/"+changed+"/src/lib.rs"]},root,pathlib.Path(folder),"crate",60)
            self.assertEqual([["store","webagent-engine"],["lone"],["webagent-engine"]],seen)
    def test_non_test_error_is_unchanged(self):
        error="Registered retained host test binary unavailable"
        self.assertEqual(module.test_failure_reason({},error),error)
        long="fixed command failed: "+"warning\n"*600+"error: the cause"
        self.assertTrue(module.test_failure_reason({},long).endswith("error: the cause"))
        self.assertLessEqual(len(module.test_failure_reason({},long)),module.FAILURE_REASON_CHARS)
    def test_a_failed_test_phase_records_its_run_row(self):
        worker=module.Executor(types.SimpleNamespace(),None,{"state_root":"/nonexistent"})
        def fail(*args):raise RuntimeError("fixed command failed: "+libtest_output("a::one"))
        worker._phase_workload=fail;job={}
        for phase in ("test","compile_test"):
            with self.assertRaises(RuntimeError)as raised:worker.phase(job,phase,"test",None,None,[],"recipe")
        self.assertEqual(job["phase_timings"][0]["failed_tests"],["a::one"]);self.assertNotIn("failed_tests",job["phase_timings"][1])
        self.assertFalse(hasattr(raised.exception,"failed_tests"))
    def test_time_queued_for_admission_does_not_shorten_the_phase_timeout(self):
        import time,types,uuid
        from unittest.mock import MagicMock
        worker=module.Executor(types.SimpleNamespace(),None,{"state_root":"/nonexistent"})
        timeouts=[]
        def command(argv,timeout=None,**kwargs):
            if argv[:2]==["docker","exec"]:timeouts.append(timeout)
            return ""
        worker.runner=MagicMock(command=MagicMock(side_effect=command),job_context=types.SimpleNamespace(),
            compiler_runtime=MagicMock(return_value={"image":"img"}),
            resource_request=MagicMock(return_value={"container_id":"a"*64,"state":"created","phase":"test"}))
        worker.resources=MagicMock(enter=MagicMock(side_effect=lambda *a,**k:time.sleep(.3)))
        worker.config={"instance":"t","service_uid":1,"service_gid":1};worker.test_rg=lambda:Path("/tools/rg")
        for name in ("pids_limit_args","test_stack_env","test_tmpfs_args","cpu_weight_args"):setattr(worker,name,MagicMock(return_value=[]))
        worker.tuning=MagicMock(return_value=1);worker.incremental=MagicMock(return_value="0")
        worker.persist_phase_log=MagicMock();worker.finish_phase=MagicMock();worker.job_lock=MagicMock()
        with tempfile.TemporaryDirectory()as folder:
            worker._phase_workload({"job_id":str(uuid.uuid4())},"test","test",Path(folder),Path(folder)/"out",["cargo","test"],"recipe",timeout=5)
        self.assertEqual(timeouts,[5])
    def test_only_the_test_step_mounts_ripgrep_and_an_app_image_runs_without_its_entrypoint(self):
        import types,uuid
        from unittest.mock import MagicMock
        def start(phase,rg,**fields):
            seen=[];job={"job_id":str(uuid.uuid4()),**fields};worker=module.Executor(types.SimpleNamespace(),None,{"instance":"t","service_uid":1,"service_gid":1})
            worker.runner=MagicMock(command=MagicMock(side_effect=lambda argv,**k:seen.append(argv)or"output\n"if argv[1]!="ps"else""),
                job_context=types.SimpleNamespace(),compiler_runtime=MagicMock(return_value={"image":"compiler"}),
                resource_request=MagicMock(return_value={"container_id":"a"*64,"state":"created","phase":phase}))
            worker.resources=MagicMock();worker.finish_phase=MagicMock();worker.job_lock=MagicMock();worker.test_rg=lambda:rg
            with tempfile.TemporaryDirectory()as folder:
                logs=worker._phase_workload(job,phase,"test",Path(folder),Path(folder)/"out",["x"],"recipe",timeout=5)
            self.assertEqual(job.get("test_rg_missing",False),phase=="test"and rg is None)
            return next(argv for argv in seen if argv[1]=="create"),logs
        mount="type=bind,src=/tools/rg,dst=/usr/local/bin/rg,readonly"
        create,logs=start("test",Path("/tools/rg"));self.assertIn(mount,create);self.assertIn("compiler",create);self.assertNotIn(module.TEST_RG_MISSING,logs)
        create,logs=start("test",None);self.assertFalse([a for a in create if"/usr/local/bin/rg"in a]);self.assertTrue(logs.startswith(module.TEST_RG_MISSING))
        create,logs=start("dependency",Path("/tools/rg"),test_app_image="app");self.assertNotIn(mount,create);self.assertIn("compiler",create)
        create,logs=start("test",Path("/tools/rg"),test_app_image="app");self.assertNotIn(mount,create);self.assertNotIn("compiler",create)
        self.assertEqual(create[create.index("--entrypoint")+1],"");self.assertIn("--no-healthcheck",create)
        self.assertEqual(create[-3:],["app","sleep","infinity"]);self.assertEqual(create[create.index("--network")+1],"none")
    def create_retry_run(self,create_errors,exec_error=None,listed=0):
        """Runs the real _phase_workload with a fake docker: each `docker create` raises the next listed error
        (None = works); returns (calls, job, raised error)."""
        import types,uuid
        from unittest.mock import MagicMock
        worker=module.Executor(types.SimpleNamespace(),None,{"state_root":"/nonexistent"})
        calls=[];errors=list(create_errors);still=[listed]
        def command(argv,timeout=None,**kwargs):
            calls.append((argv[1],timeout))
            if argv[1]=="ps":
                # #527: a timed-out create Docker is still finishing keeps the name listed for `listed` polls.
                if still[0]>0:still[0]-=1;return "abc123\n"
                return ""
            if argv[1]=="create"and errors:
                error=errors.pop(0)
                if error:raise error
            if argv[1]=="exec"and exec_error:raise exec_error
            return ""
        worker.runner=MagicMock(command=MagicMock(side_effect=command),job_context=types.SimpleNamespace(),
            compiler_runtime=MagicMock(return_value={"image":"img"}),
            resource_request=MagicMock(return_value={"container_id":"a"*64,"state":"created","phase":"test"}))
        worker.resources=MagicMock()
        worker.config={"instance":"t","service_uid":1,"service_gid":1};worker.test_rg=lambda:Path("/tools/rg")
        for name in ("pids_limit_args","test_stack_env","test_tmpfs_args","cpu_weight_args"):setattr(worker,name,MagicMock(return_value=[]))
        worker.tuning=MagicMock(return_value=1);worker.incremental=MagicMock(return_value="0")
        worker.persist_phase_log=MagicMock();worker.finish_phase=MagicMock();worker.job_lock=MagicMock()
        job={"job_id":str(uuid.uuid4())};raised=None
        with tempfile.TemporaryDirectory()as folder,patch.object(module.time,"sleep"):
            try:worker._phase_workload(job,"test","test",Path(folder),Path(folder)/"out",["cargo","test"],"recipe",timeout=5)
            except BaseException as error:raised=error
        self.assertEqual(worker.resources.enter.call_count,1)  # one reservation, kept across tries
        return calls,job,raised
    def test_container_create_timeout_is_retried_once_then_runs(self):
        calls,job,raised=self.create_retry_run([TimeoutError("fixed build task timeout after 30s; stage checking_source")])
        self.assertIsNone(raised)
        self.assertEqual([c[0]for c in calls[:5]],["create","rm","ps","create","start"])
        self.assertEqual((calls[0],calls[3],calls[4]),(("create",30),("create",90),("start",30)))
        # The name wait's calls stay within NAME_FREE_SECONDS in all (#527 review).
        self.assertLessEqual(calls[1][1],60);self.assertLessEqual(calls[2][1],30)
        self.assertEqual(job["container_create_retries"][0]["reason"],"create timed out")
        self.assertEqual([r["attempt"]for r in job["container_create_retries"]],[1])
        self.assertEqual([c for c in calls if c[0]=="exec"],[("exec",5)])
    def test_container_create_that_never_answers_names_the_real_step(self):
        calls,job,raised=self.create_retry_run([TimeoutError("t")]*3)
        self.assertIsInstance(raised,module.ContainerNotStarted);self.assertIn("starting the build container",str(raised))
        self.assertEqual([c for c in calls if c[0]=="create"],[("create",30),("create",90),("create",90)])
        self.assertFalse(any(c[0]in("start","exec")for c in calls));self.assertEqual(len(job["container_create_retries"]),3)
    def test_a_retry_waits_until_the_timed_out_create_frees_its_name(self):
        """#527 (job 722ab49b): the first create timed out while Docker went on making it, so tries 2 and 3 failed
        at once on the name. The retry now removes and waits until the name is free, then creates once."""
        conflict=RuntimeError("Conflict. The container name /webagent-build-x is already in use by container 0123abcd")
        calls,job,raised=self.create_retry_run([TimeoutError("t"),conflict],listed=2)
        self.assertIsNone(raised)
        kinds=[c[0]for c in calls]
        self.assertEqual(kinds[:kinds.index("start")],["create","rm","ps","rm","ps","rm","ps","create","rm","ps","create"])
        self.assertEqual([r["reason"]for r in job["container_create_retries"]],["create timed out","name in use"])
        self.assertNotIn("0123abcd",json.dumps(job),"Docker's own text is not kept")
    def test_a_name_that_never_frees_ends_the_tries_as_not_started(self):
        with patch.object(module.Executor,"NAME_FREE_SECONDS",0):
            calls,job,raised=self.create_retry_run([TimeoutError("t")],listed=99)
        self.assertIsInstance(raised,module.ContainerNotStarted);self.assertIn("name stayed in use",str(raised))
        self.assertEqual([c[0]for c in calls].count("create"),1)
    def test_stop_request_during_container_create_is_not_retried(self):
        calls,job,raised=self.create_retry_run([PermissionError("host job stop requested")])
        self.assertIsInstance(raised,PermissionError);self.assertEqual([c[0]for c in calls],["create"])
        self.assertNotIn("container_create_retries",job)
    def test_started_program_is_never_retried(self):
        calls,job,raised=self.create_retry_run([None],exec_error=TimeoutError("fixed build task timeout"))
        self.assertIsInstance(raised,TimeoutError);self.assertEqual([c[0]for c in calls].count("create"),1)
        self.assertNotIn("container_create_retries",job)
    def test_a_phase_records_where_its_seconds_go_outside_the_container(self):
        # RELEASE CRITICAL PATH items 5-7 (12-20): 25-100 s per server step went outside the container, unexplained.
        import time,types,uuid
        from unittest.mock import MagicMock
        worker=module.Executor(types.SimpleNamespace(),None,{"state_root":"/nonexistent"})
        context=types.SimpleNamespace()
        def command(argv,timeout=None,**kwargs):
            if argv[:2]==["docker","create"]:time.sleep(.2)
            if argv[:2]==["docker","exec"]:context.last_observation={"verification_id":context.verification_id,"phase":"test"}
            return ""
        worker.runner=MagicMock(command=MagicMock(side_effect=command),job_context=context,resource_progress=lambda job:None,
            compiler_runtime=MagicMock(return_value={"image":"img"}),
            resource_request=MagicMock(return_value={"container_id":"a"*64,"state":"created","phase":"test"}))
        worker.resources=MagicMock(enter=MagicMock(side_effect=lambda *a,**k:time.sleep(.3)))
        worker.config={"instance":"t","service_uid":1,"service_gid":1};worker.test_rg=lambda:Path("/tools/rg")
        for name in ("pids_limit_args","test_stack_env","test_tmpfs_args","cpu_weight_args"):setattr(worker,name,MagicMock(return_value=[]))
        worker.tuning=MagicMock(return_value=1);worker.incremental=MagicMock(return_value="0")
        worker.persist_phase_log=MagicMock();worker.finish_phase=MagicMock()
        job={"job_id":str(uuid.uuid4())}
        with tempfile.TemporaryDirectory()as folder:
            worker.phase(job,"test","test",Path(folder),Path(folder)/"out",["cargo","test"],"recipe",timeout=5)
        marks=job["phase_timings"][-1]["marks"]
        steps=["runtime","admitted","created","identified","started","exec","exited","cleaned"]
        self.assertEqual([k for k in marks if k!="at"],steps)
        self.assertEqual([marks[k] for k in steps],sorted(marks[k] for k in steps))
        self.assertGreaterEqual(marks["admitted"],0.3);self.assertGreaterEqual(marks["created"]-marks["admitted"],0.2)
        self.assertEqual(job["execution_history"][-1]["marks"],marks)
        self.assertIsNone(context.phase_marks)  # never carried into a later phase on this thread
    def test_published_base_verdict_phrases(self):
        host=fixtures.host
        self.assertEqual(host.rust_base_verdict_line({"status":"compared","published":{"commit":"abcdef123456"},"failed":["a::one"],"passed":[],"unknown":[]}),
                         "also fails on published abcdef12: pre-existing, not caused by this task: a::one")
        self.assertEqual(host.rust_base_verdict_line({"status":"compared","published":{"commit":"abcdef123456"},"failed":[],"passed":["a::one"],"unknown":[]}),
                         "passes on published abcdef12: caused by this task: a::one")
        self.assertIn("published-base result unavailable for: c::three",host.rust_base_verdict_line(
            {"status":"compared","published":{"commit":"abcdef123456"},"failed":["a::one"],"passed":["b::two"],"unknown":["c::three"]}))
        self.assertEqual(host.rust_base_verdict_line({"status":"unavailable","reason":"no artifacts"}),
                         "not measured whether it also fails without this change: no artifacts")
        self.assertEqual(host.rust_base_verdict_line({"status":"unavailable","reason":""}),"");self.assertEqual(host.rust_base_verdict_line(None),"")
        self.assertEqual(host.rust_base_verdict_line({"status":"compared","published":{"source_sha256":"ab"*32},"failed":["a::one"],"live_changed":["config/x.json","docs/y.md"]}),
                         "also fails on published base abababababab: pre-existing, not caused by this task: a::one (edited live since then: config/x.json)")

class PublishedBaseTestVerdictTests(unittest.TestCase):
    """12-24, #689: 18 of 19 comparisons gave no answer, because base.tar (what the task was written on) was held against
    the digest of the release the task was merged onto (admitted_base.tar)."""
    NAMES=("execution_entries","execution_archive","execution_live","execution_application_blob","execution_source_digest","execution_source_digest_blob")
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup);self.root=Path(self.temp.name)
        self.state=self.root/"state";self.job_id=str(uuid.uuid4());self.folder=self.state/self.job_id;self.folder.mkdir(parents=True)
        self.runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in self.NAMES})
        self.worker=module.Executor(self.runner,None,{"state_root":str(self.state)})
        self.job={"job_id":self.job_id,"changed_paths":["v3/src/main.rs","v3/src/added.rs"]}
        self.job["rust_test_rerun"]={"status":"rerun","tests":{"mod::test":"failed"}}
        self.task({"v3/src/main.rs":"older"},{"v3/src/main.rs":"mine","v3/src/added.rs":"mine"})
        self.save({},{"v3/src/main.rs":"mine","v3/src/added.rs":"mine"})
        self.manifest={"tests":[{"file":"tests/webagent_v3-0123456789abcdef","target_name":"webagent-v3","source_path":"/build/src/main.rs","kind":["bin"],"package_id":"x"}]}
        self.calls=[]
    def source(self,extra):
        return fixtures.context(extra={"v3/src/main.rs":"fn main() {}","v3/config/embedded.json":"released","v3/config/read.json":"released",
            "v3/live-files.json":json.dumps({"version":1,"files":["config/read.json","config/embedded.json"]}),**extra})
    def task(self,before,after,job_id=None):
        folder=self.state/(job_id or self.job_id);folder.mkdir(exist_ok=True)
        for name,extra in(("base.tar",before),("task.tar",after)):(folder/name).write_bytes(self.source(extra))
    def save(self,published,candidate):
        for name,field,extra in(("admitted_base.tar","base_inputs_sha256",published),("candidate.tar","inputs_sha256",candidate)):
            blob=self.source(extra);(self.folder/name).write_bytes(blob);self.job[field]=fixtures.host.context_digest(blob)[0]
    def extract(self,root,blob):fixtures.host.release.extract(root,blob,fixtures.host.context_digest)
    def phase(self,job,phase,kind,source,output,argv,recipe,timeout=3600):
        self.calls.append((phase,recipe,argv,timeout));self.seen={name:(source/name).read_text()for name in("src/main.rs","config/read.json")}
        self.assertFalse((source/"src/added.rs").exists())
        if recipe=="engine:rust1.90:base-compare":return self.response
        raise AssertionError(recipe)
    def run_compare(self,response,cached=True):
        self.response=response
        root=self.state/"execution"/self.job_id
        with unittest.mock.patch.object(self.worker,"cached_engine",return_value=(root/"fake-artifacts",{"job_id":"base-job"})if cached else None), \
             unittest.mock.patch.object(self.worker,"compiler_recipe",return_value="recipe"), \
             unittest.mock.patch.object(self.worker,"test_manifest",return_value=self.manifest), \
             unittest.mock.patch.object(self.worker,"restore_test_support"), \
             unittest.mock.patch.object(self.worker,"phase",side_effect=self.phase):
            result=self.worker.compare_failed_tests_to_base(self.job,["mod::test"],root,self.extract)
        self.assertFalse(root.exists()and any(p.name.startswith("published-base-")for p in root.iterdir()))
        return result
    def keep(self,compiled):
        """A finished build's record, its tests compiled from these bytes."""
        files=self.runner.execution_entries(self.source({}));folder=self.state/"engine-artifacts";folder.mkdir(exist_ok=True)
        (folder/(uuid.uuid4().hex+".json")).write_text(json.dumps({"recipe":"recipe","release_mode":"dev","rust_inputs":self.worker.rust_inputs(files),
            "compiled_inputs":{name:hashlib.sha256(text.encode()).hexdigest()for name,text in compiled.items()}}))
    def test_kept_tests_run_only_the_failing_names_on_the_release_the_task_was_merged_onto(self):
        failed=self.run_compare("BASE_TEST_FAILED mod::test\n")
        self.assertEqual((failed["status"],failed["verdict"],failed["failed"],failed["passed"]),("compared","pre_existing",["mod::test"],[]))
        self.assertEqual((failed["artifacts"],failed["live_changed"]),("cached",[]));self.assertEqual(self.seen["src/main.rs"],"fn main() {}")
        self.assertEqual(failed["published"],{"source_sha256":self.job["base_inputs_sha256"]})
        passed=self.run_compare("BASE_TEST_PASSED mod::test\n")
        self.assertEqual((passed["status"],passed["verdict"],passed["failed"],passed["passed"]),("compared","caused_by_task",[],["mod::test"]))
        self.assertEqual({call[1]for call in self.calls},{"engine:rust1.90:base-compare"});self.assertEqual(len(self.calls),2)
        self.assertIn("--exact",self.calls[0][2][2]);self.assertIn("mod::test",self.calls[0][2]);self.assertLessEqual(self.calls[0][3],module.BASE_TEST_COMPARE_SECONDS)
        self.assertRegex(self.calls[0][2][2],r"^DEADLINE=\d+\n")
    def test_a_fast_and_a_full_build_answer_for_each_other_and_a_stable_one_for_neither(self):
        root=self.state/"execution"/self.job_id
        for mode,kept,answers in(("light","dev",True),("dev","light",True),("light","stable",False),("stable","dev",False),("stable","light",False)):
            self.job["release_mode"]=mode
            with unittest.mock.patch.object(self.worker,"cached_engine",side_effect=lambda blob,output,wanted,deadline:(root/"kept",{"job_id":kept})if wanted==kept else None), \
                 unittest.mock.patch.object(self.worker,"compiler_recipe",return_value="recipe"), \
                 unittest.mock.patch.object(self.worker,"test_manifest",return_value=self.manifest), \
                 unittest.mock.patch.object(self.worker,"restore_test_support"), \
                 unittest.mock.patch.object(self.worker,"phase",return_value="BASE_TEST_FAILED mod::test\n"):
                result=self.worker.compare_failed_tests_to_base(self.job,["mod::test"],root,self.extract)
            self.assertEqual("compared"if answers else"unavailable",result["status"],(mode,kept))
    def test_a_live_edit_is_part_of_the_comparison(self):
        self.save({},{"v3/src/main.rs":"mine","v3/src/added.rs":"mine","v3/config/read.json":"edited live"})
        result=self.run_compare("BASE_TEST_FAILED mod::test\n")
        self.assertEqual((self.seen["config/read.json"],result["live_changed"]),("edited live",["config/read.json"]))
        # A release resumed after a decision counts everybody's live edits among its own paths.
        self.job["changed_paths"].append("v3/config/read.json");self.run_compare("BASE_TEST_FAILED mod::test\n")
        self.assertEqual(self.seen["config/read.json"],"edited live")
    def test_a_live_file_the_change_edits_goes_back_to_what_its_author_started_from(self):
        code={"v3/src/main.rs":"mine","v3/src/added.rs":"mine"};self.job["changed_paths"].append("v3/config/read.json")
        self.task({"v3/config/read.json":"live before"},{**code,"v3/config/read.json":"mine"});self.save({},{**code,"v3/config/read.json":"mine"})
        result=self.run_compare("BASE_TEST_FAILED mod::test\n")
        self.assertEqual((self.seen["config/read.json"],result["live_changed"]),("live before",["config/read.json"]));self.calls=[]
        self.save({},{**code,"v3/config/read.json":"mine and theirs"});result=self.run_compare("BASE_TEST_PASSED mod::test\n")
        self.assertEqual((result["reason"],self.calls),("somebody else also edited a file of this change: config/read.json",[]))
        # Merged releases: each member's own start; two members on one live file is refused as well.
        self.save({},{**code,"v3/config/read.json":"mine"});members=[str(uuid.uuid4())for _ in range(2)];self.job["merge_members"]=members
        (self.folder/"base.tar").unlink();self.task({"v3/config/read.json":"live before"},{"v3/config/read.json":"mine"},members[0]);self.task({},code,members[1])
        self.assertEqual(self.run_compare("BASE_TEST_FAILED mod::test\n")["verdict"],"pre_existing");self.assertEqual(self.seen["config/read.json"],"live before")
        self.task({},{"v3/config/read.json":"mine"},members[1]);self.assertIn("somebody else also edited",self.run_compare("")["reason"])
    def test_a_test_that_fails_only_sometimes_is_never_blamed_on_the_task(self):
        self.job["rust_test_rerun"]["tests"]={"mod::test":"passed"};result=self.run_compare("BASE_TEST_PASSED mod::test\n")
        self.assertEqual((result["status"],self.calls),("unavailable",[]));self.assertIn("fails only sometimes",result["reason"])
        for rerun in({"status":"unavailable","tests":{}},{"status":"rerun","tests":{"mod::test":"unknown"}},None):
            self.job["rust_test_rerun"]=rerun;result=self.run_compare("BASE_TEST_PASSED mod::test\n")
            self.assertEqual((result["status"],result["passed"],result["tests"]),("unavailable",[],{"mod::test":"unknown"}));self.assertIn("not run a second time",result["reason"])
            self.assertEqual(self.run_compare("BASE_TEST_FAILED mod::test\n")["verdict"],"pre_existing")
    def test_one_end_time_covers_the_wait_for_a_place_and_the_container_start(self):
        """The wait itself: test_build_service, test_a_check_queued_behind_a_running_holder..."""
        limits=[];runner=self.runner;runner.job_context=types.SimpleNamespace(phase_deadline=time.monotonic()+3)
        def refuse(argv,timeout=None,**_):limits.append(timeout);raise TimeoutError("late")
        runner.command=refuse
        with self.assertRaises(TimeoutError):self.worker.create_phase_container(self.job,"n",["docker","create"],lambda name:None)
        self.assertEqual(len(limits),1);self.assertLessEqual(limits[0],3)
        self.worker.runner=runner;runner.job_context.phase_deadline=None
        with unittest.mock.patch.object(self.worker,"phase",side_effect=lambda *a,**k:self.held.append(runner.job_context.phase_deadline)or"BASE_TEST_FAILED mod::test\n"),\
             unittest.mock.patch.object(self.worker,"cached_engine",return_value=(self.root/"x",{"job_id":"b"})),\
             unittest.mock.patch.object(self.worker,"test_manifest",return_value=self.manifest),unittest.mock.patch.object(self.worker,"restore_test_support"):
            self.held=[];began=time.monotonic();self.worker.compare_failed_tests_to_base(self.job,["mod::test"],self.state/"execution"/self.job_id,self.extract)
        self.assertAlmostEqual(self.held[0]-began,module.BASE_TEST_COMPARE_SECONDS,delta=2);self.assertIsNone(runner.job_context.phase_deadline)
    def test_a_live_edit_that_is_compiled_in_is_named_not_measured_with_the_old_value(self):
        """12-24 cc541668: callbacks.json was switched on live; the kept tests hold the old value and would have passed."""
        self.save({},{"v3/src/main.rs":"mine","v3/src/added.rs":"mine","v3/config/embedded.json":"edited live"})
        self.keep({"v3/config/embedded.json":"released","v3/src/main.rs":"fn main() {}"})
        self.keep({"v3/config/embedded.json":"released","v3/src/main.rs":"another source"})
        result=self.run_compare("",cached=False)
        self.assertEqual((result["status"],result["suspect_live"],self.calls),("unavailable",["config/embedded.json"],[]))
        self.assertIn("edited live, and that edit may be the cause: config/embedded.json",result["reason"])
    def test_without_kept_tests_it_says_so_and_never_compiles(self):
        self.keep({"v3/src/main.rs":"another source"})
        with unittest.mock.patch.object(self.worker,"dependencies",side_effect=AssertionError("compiled")):result=self.run_compare("",cached=False)
        self.assertEqual((result["status"],self.calls),("unavailable",[]));self.assertIn("no finished build",result["reason"]);self.assertNotIn("suspect_live",result)
    def test_source_that_is_gone_or_was_moved_onto_a_newer_release_is_refused(self):
        self.job["base_inputs_sha256"]="0"*64;self.assertIn("another release went live",self.run_compare("")["reason"])
        (self.folder/"admitted_base.tar").unlink();self.assertIn("is gone",self.run_compare("")["reason"]);self.assertEqual(self.calls,[])
    def test_the_limit_covers_the_copy_and_a_late_test_is_never_called_failed(self):
        late=self.run_compare("BASE_TEST_TIMEOUT mod::test\n");self.assertEqual((late["status"],late["tests"]),("unavailable",{"mod::test":"unknown"}))
        self.assertIn("longer than its limit of 90 seconds",late["reason"]);self.calls=[]
        with unittest.mock.patch.object(module,"BASE_TEST_COMPARE_SECONDS",0):late=self.run_compare("BASE_TEST_FAILED mod::test\n")
        self.assertIn("longer than its limit",late["reason"]);self.assertEqual(self.calls,[])
        locks=[];self.runner.plugin_build_lock=lambda *args:locks.append(args)or contextlib.nullcontext()
        with self.worker.target_lock(time.monotonic()+30):pass
        with self.worker.target_lock():pass
        self.assertEqual((locks[0][0],locks[1]),("execution-targets",("execution-targets",)));self.assertLessEqual(locks[0][1],30)
        with unittest.mock.patch.object(module.subprocess,"run",side_effect=module.subprocess.TimeoutExpired("x",5))as run:
            self.assertEqual(self.worker.take_kept_output(self.root/"a",self.root/"b",{},5),"failed")
        self.assertEqual(run.call_args.kwargs["timeout"],5)
    def test_the_script_stops_at_its_deadline(self):
        output=self.root/"output";tests=output/"artifacts/tests";tests.mkdir(parents=True)
        fake=tests/"suite-1";fake.write_text('#!/bin/sh\n[ "$1" = --list ] && { echo "a::quick: test"; echo "a::slow: test"; echo "a::bad: test"; exit 0; }\n'
            '[ "$2" = a::slow ] && sleep 30\n[ "$2" = a::bad ] && exit 101\necho "test $2 ... ok"\n');fake.chmod(0o755)
        script=self.worker.BASE_TEST_SCRIPT.replace("/output",str(output)).replace('"$(rustc --print target-libdir)','"')
        # The check sandbox mounts /tmp noexec: start the stand-in through sh.
        for old,new,count in (('[ -x "$b" ]','[ -f "$b" ]',2),('run "$b" ','run sh "$b" ',3)):
            self.assertEqual(script.count(old),count);script=script.replace(old,new)
        def run(head,*names):return subprocess.run(["sh","-c",head+script,"base-compare",*names],capture_output=True,text=True,timeout=20).stdout.split("\n")[:-1]
        self.assertEqual(run("","a::quick","a::bad","a::gone"),["BASE_TEST_PASSED a::quick","BASE_TEST_FAILED a::bad","BASE_TEST_MISSING a::gone"])
        self.assertEqual(run("DEADLINE=%d\n"%(time.time()+3),"a::quick","a::bad","a::slow","a::quick"),
                         ["BASE_TEST_PASSED a::quick","BASE_TEST_FAILED a::bad","BASE_TEST_TIMEOUT a::slow","BASE_TEST_TIMEOUT a::quick"])
        self.assertEqual(run("DEADLINE=1\n","a::quick"),["BASE_TEST_TIMEOUT a::quick"])

class RerunAloneTests(unittest.TestCase):
    setUp,NAMES,source,task,save=(getattr(PublishedBaseTestVerdictTests,name)for name in("setUp","NAMES","source","task","save"))
    def phase(self,job,phase,kind,source,output,argv,recipe,timeout=3600):
        self.calls.append((phase,recipe,argv))
        if recipe=="engine:rust1.90:rerun-alone":return self.response
        raise AssertionError(recipe)
    def rerun(self,response,names):
        self.response=response;out=self.root/"out";out.mkdir(exist_ok=True)
        with unittest.mock.patch.object(self.worker,"test_manifest",return_value=self.manifest), \
             unittest.mock.patch.object(self.worker,"restore_test_support"), \
             unittest.mock.patch.object(self.worker,"phase",side_effect=self.phase):
            return self.worker.rerun_failed_tests_alone(self.job,names,self.root/"app",out,out/"artifacts")
    def test_passing_alone_is_flaky_and_failing_again_is_not(self):
        result=self.rerun("BASE_TEST_PASSED a::one\nBASE_TEST_FAILED b::two\n",["a::one","b::two","c::gone"])
        self.assertEqual(result["status"],"rerun");self.assertEqual(result["flaky"],["a::one"])
        self.assertEqual(result["tests"],{"a::one":"passed","b::two":"failed","c::gone":"unknown"})
        self.assertIn("rerun-alone",self.calls[0][2])
        line=fixtures.host.rust_rerun_line(result)
        self.assertIn("flaky: passed on rerun alone",line);self.assertIn("a::one",line);self.assertIn("failed again alone: b::two",line)
    def test_no_names_or_error_is_unavailable(self):
        self.assertEqual(self.rerun("",[])["status"],"unavailable")
        def boom(*args,**kwargs):raise RuntimeError("no executables")
        with unittest.mock.patch.object(self.worker,"test_manifest",side_effect=boom):
            result=self.worker.rerun_failed_tests_alone(self.job,["a::one"],self.root,self.root,self.root)
        self.assertEqual(result["status"],"unavailable");self.assertIn("no executables",result["reason"])
        self.assertEqual(fixtures.host.rust_rerun_line(result),"")

class CheckBudgetTests(unittest.TestCase):
    def test_admission_waits_are_not_charged(self):
        job={"admission_wait_seconds":5.0}
        start=module.time.monotonic()-400
        # 400 s since start, of which 360 s were spent waiting for admission after start.
        job["admission_wait_seconds"]=365.0
        self.assertGreaterEqual(module.Executor.budget_left(job,600,start,5.0),559)
        self.assertLessEqual(module.Executor.budget_left(job,600,start,5.0),561)
        self.assertLessEqual(module.Executor.budget_left({},600,start,0),201)

class HostFocusedVerificationTests(unittest.TestCase):
    def setUp(self):
        import json
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup);self.root=Path(self.temp.name)
        self.source=self.root/"source";self.output=self.root/"output";self.output.mkdir()
        self.blob=fixtures.context(extra={"v3/src/main.rs":"fn main() {}","v3/config/prompts.json":"{}"})
        fixtures.host.release.extract(self.source,self.blob,fixtures.host.context_digest)
        self.runner=types.SimpleNamespace(**{name:getattr(fixtures.host.Runner,name)for name in ("execution_source_digest","execution_application_blob","execution_entries")},resource_progress=lambda job:None,compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64})
        self.worker=module.Executor(self.runner,None,{"state_root":str(self.root/"state")});self.calls=[]
        self.job={"job_id":str(uuid.uuid4()),"inputs_sha256":fixtures.host.context_digest(self.blob)[0],"changed_paths":["v3/src/engine_components.rs"]}
        (self.output/"dependency-metadata.json").write_text('{"packages":[]}')
        def phase(*args):self.calls.append(args);return "test result: ok. 1 passed; 0 failed; 0 ignored\n"
        self.worker.phase=phase
    def run_focus(self):return self.worker.focused_tests(self.job,self.source/"v3",self.output)
    def test_a_failed_focused_run_names_the_test_in_entry_and_reason(self):
        def phase(*args):raise RuntimeError("fixed command failed: "+libtest_output("a::one"))
        self.worker.phase=phase
        with self.assertRaisesRegex(ValueError,"^Focused verification failed: [^:]+(::[^:]+)*: failing tests: a::one")as raised:self.run_focus()
        entry=self.job["focused_verification"]["runs"][0]
        self.assertEqual(entry["failed_tests"],["a::one"]);self.assertIn("boom in a::one",entry["failure_excerpt"])
        self.assertTrue(entry["reason"].startswith("failing tests: a::one"))
        self.assertEqual(fixtures.host.failure_fields(raised.exception)["failing_tests"],["a::one"])
        self.assertEqual(fixtures.host.failure_fields(raised.exception)["failure_kind"],"test")
    def test_host_tests_precede_three_component_packages(self):
        metadata={"packages":[{"source":None,"name":"component"+str(n),"manifest_path":"/build/crates/component"+str(n)+"/Cargo.toml"}for n in range(4)]}
        changed=["v3/crates/component"+str(n)+"/src/lib.rs"for n in range(4)]
        plan=self.worker.focused_test_plan(changed+["v3/src/engine_components.rs"],metadata)
        self.assertEqual([p["test"]for p in plan if "test"in p],[r["test"]for r in module.HOST_FOCUSED_REGISTRY])
        self.assertEqual([p["package"]for p in plan if "test"not in p],["component0","component1","component2"])
    def test_moved_engine_sources_retain_host_regressions(self):
        for path in ["v3/src/engine/loop/run.rs", "v3/src/engine/context/tool_output.rs", "v3/src/engine/components.rs", "v3/crates/modules/engine/src/runtime/run.rs", "v3/crates/modules/engine/host/mod.rs"]:
            plan=self.worker.focused_test_plan([path],{})
            self.assertEqual([row["id"] for row in plan],[row["id"] for row in module.HOST_FOCUSED_REGISTRY])
    def test_each_registry_selects_only_relevant_host_checks(self):
        plan=self.worker.focused_test_plan(["v3/crates/modules/models/host/provider/mod.rs"],{})
        self.assertEqual([p["id"]for p in plan],["host-prompt-restoration"])
        plan=self.worker.focused_test_plan(["v3/crates/modules/models/src/provider.rs"],{})
        self.assertEqual([p["id"]for p in plan],["host-prompt-restoration"])
        plan=self.worker.focused_test_plan(["v3/plugins/engine/context-assets/component.json"],{})
        self.assertEqual([p["id"]for p in plan],["host-offline-descriptor-identity"])
        for path in ["v3/ui/chat/a.js","v3/sandbox.py","v3/docs/context.md","v3/src/unrelated.rs","v3/crates/unrelated/src/lib.rs"]:
            self.assertEqual(self.worker.focused_test_plan([path],{}),[])
    def test_exact_names_profile_input_recipe_counts_and_timing(self):
        self.run_focus();proof=self.job["focused_verification"]
        self.assertEqual(proof["status"],"passed");self.assertEqual(proof["inputs_sha256"],self.job["inputs_sha256"])
        self.assertEqual(proof["policy_sha256"],module.HOST_FOCUSED_POLICY_SHA256)
        self.assertEqual(len(proof["runs"]),2)
        for run,call in zip(proof["runs"],self.calls):
            self.assertEqual(run["matched"],1);self.assertTrue(run["inputs_unchanged"]);self.assertEqual(run["feature_profile"],"default")
            self.assertIn("--exact",call[5]);self.assertIn("--lib"if run.get("target_kind")=="lib"else"--bin",call[5]);self.assertGreater(call[7],0);self.assertLessEqual(call[7],120)
            self.assertGreaterEqual(run["seconds"],0);self.assertEqual(run["status"],"passed")
        self.assertFalse((self.root/"state/verification-certificates").exists())
    def test_zero_and_ignored_only_results_fail_before_next_check(self):
        for log in ["test result: ok. 0 passed; 0 failed; 0 ignored", "test result: ok. 0 passed; 0 failed; 1 ignored", "compiled successfully"]:
            self.calls=[]
            def zero(*args):self.calls.append(args);return log
            self.worker.phase=zero
            with self.assertRaisesRegex(ValueError,"Zero matched assertions"):self.run_focus()
            self.assertEqual(len(self.calls),1);self.assertEqual(self.job["focused_verification"]["status"],"failed")
    def package_job(self):
        (self.output/"dependency-metadata.json").write_text('{"packages":[{"source":null,"name":"empty-host","manifest_path":"/build/crates/empty/Cargo.toml"}]}')
        self.job["changed_paths"]=["v3/crates/empty/src/lib.rs"]
    def test_package_without_tests_passes_and_is_recorded(self):
        self.package_job();empty="running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        self.worker.phase=lambda *args:empty+empty
        log=self.run_focus();proof=self.job["focused_verification"]
        self.assertEqual(proof["status"],"passed");run=proof["runs"][0]
        self.assertEqual((run["package"],run["status"],run["matched"],run["no_tests"]),("empty-host","passed",0,True))
        self.assertIn("Package empty-host has no tests",log);self.assertIn("required workspace suite follows",log)
    def test_package_zero_results_that_are_not_empty_still_fail(self):
        self.package_job()
        for log in ["compiled successfully","test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out",
                    "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out",
                    "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\ntest result: ok. 0 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out"]:
            self.worker.phase=lambda *args,log=log:log
            with self.assertRaisesRegex(ValueError,"Zero matched assertions"):self.run_focus()
            self.assertNotIn("no_tests",self.job["focused_verification"]["runs"][0])
        self.worker.phase=lambda *args:"test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
        with self.assertRaises(ValueError):self.run_focus()
        self.assertEqual(self.job["focused_verification"]["status"],"failed")
    def test_registered_exact_test_with_empty_result_still_fails(self):
        self.worker.phase=lambda *args:"test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        with self.assertRaisesRegex(ValueError,"Zero matched assertions"):self.run_focus()
    def test_content_and_mode_mutation_reject_successful_assertions(self):
        path=self.source/"v3/config/prompts.json";original=path.read_bytes();mode=path.stat().st_mode&0o777
        for mutation in [lambda:path.write_bytes(b"changed"),lambda:path.chmod(mode^0o100)]:
            def changed(*args):mutation();return "test result: ok. 1 passed; 0 failed"
            self.worker.phase=changed
            with self.assertRaisesRegex(ValueError,"including file modes"):self.run_focus()
            run=self.job["focused_verification"]["runs"][0];self.assertEqual(run["status"],"input_mutated");self.assertFalse(run["inputs_unchanged"])
            path.write_bytes(original);path.chmod(mode)
    def test_cancellation_is_not_a_reusable_pass(self):
        def cancel(*args):raise PermissionError("fixture cancellation")
        self.worker.phase=cancel
        with self.assertRaises(PermissionError):self.run_focus()
        self.assertEqual(self.job["focused_verification"]["status"],"cancelled")
        self.assertEqual(self.job["focused_verification"]["runs"][0]["status"],"cancelled")
    def test_early_failure_stops_full_and_optimized_pipeline(self):
        self.pipeline(False)
    def test_success_continues_into_full_suite_then_optimized_pipeline(self):
        self.pipeline(True)
    def pipeline(self,success):
        from unittest.mock import patch
        job={**self.job,"job_id":str(uuid.uuid4())};phases=[]
        def dependency(job,application,output,**kwargs):
            (output/"dependency-metadata.json").write_text('{"packages":[]}');return "offline ready\n"
        def phase(job,phase,kind,source,output,argv,recipe,*args,cargo_home=None):
            phases.append((phase,recipe))
            if "focused-v2"in recipe and not success:raise RuntimeError("host regression")
            if phase=="compile_release":
                # The release compile mounts its own Cargo home copy, so it never waits on the suite's package-cache lock.
                self.assertEqual(cargo_home,output/"cargo-release");self.assertTrue(cargo_home.is_dir())
                raise RuntimeError("optimized pipeline reached")
            return "test result: ok. 1 passed; 0 failed\n"
        manifest={"tests":[{"file":"tests/webagent_v3-0123456789abcdef","target_name":"webagent-v3","source_path":"/build/src/main.rs","kind":["bin"],"package_id":"path+file:///build#webagent-v3@0.1.0"},{"file":"tests/webagent_engine-fedcba9876543210","target_name":"webagent_engine","source_path":"/build/crates/modules/engine/src/lib.rs","kind":["lib"],"package_id":"path+file:///build/crates/modules/engine#webagent-engine@0.1.0"}]}
        with patch.object(self.worker,"smoke_artifact",return_value="{}"),patch.object(self.worker,"linked_smoke",return_value={"mode":"linked"}),patch.object(self.worker,"dependency_snapshot",return_value=""),patch.object(self.worker,"retain_test_manifest",return_value=manifest)as retain,patch.object(self.worker,"test_manifest",return_value=manifest),patch.object(self.worker,"validate_compiler_recipe",return_value=False),patch.object(self.worker,"cached_engine",return_value=None),patch.object(self.worker,"seed_cargo_cache",return_value=False),patch.object(self.worker,"dependencies",side_effect=dependency),patch.object(self.worker,"phase",side_effect=phase):
            with self.assertRaisesRegex((ValueError,RuntimeError),"optimized pipeline reached"if success else"host regression"):
                self.worker.engine(job,self.blob,lambda root,blob:fixtures.host.release.extract(root,blob,fixtures.host.context_digest),fixtures.host.context_digest)
        retain.assert_called_once()
        required=[p for p in phases if p[1]=="engine:rust1.90:test"]
        self.assertEqual(bool(required),success);self.assertEqual(any(p[0]=="compile_release"for p in phases),success)
        self.assertFalse((self.root/"state/execution"/job["job_id"]/"verified.json").exists())
        if success:self.assertFalse((self.root/"state/execution"/job["job_id"]/"output/cargo-release").exists())

    def test_missing_required_source_is_reported_as_failed_input_guard(self):
        def deleted(*args):(self.source/"v3/Cargo.lock").unlink();return "test result: ok. 1 passed; 0 failed"
        self.worker.phase=deleted
        with self.assertRaisesRegex(ValueError,"provider::tests::.*including file modes"):self.run_focus()
        self.assertEqual(self.job["focused_verification"]["runs"][0]["status"],"input_mutated")

    def test_retained_host_binary_uses_exact_test_with_no_compiler(self):
        from unittest.mock import patch
        manifest={"tests":[{"file":"tests/webagent_v3-0123456789abcdef","target_name":"webagent-v3","source_path":"/build/src/main.rs","kind":["bin"],"package_id":"path+file:///build#webagent-v3@0.1.0"},{"file":"tests/webagent_engine-fedcba9876543210","target_name":"webagent_engine","source_path":"/build/crates/modules/engine/src/lib.rs","kind":["lib"],"package_id":"path+file:///build/crates/modules/engine#webagent-engine@0.1.0"}]}
        with patch.object(self.worker,"test_manifest",return_value=manifest):self.worker.focused_tests(self.job,self.source/"v3",self.output,retained=self.output/"artifacts")
        self.assertEqual(len(self.calls),2)
        for call,expected in zip(self.calls,["webagent_v3-0123456789abcdef","webagent_engine-fedcba9876543210"]):self.assertEqual(call[5][0],"/output/artifacts/tests/"+expected);self.assertIn("--exact",call[5]);self.assertNotIn("cargo",call[5])
        self.assertEqual(self.job["focused_verification"]["reuse"],"verified_retained_test_binaries")

    def test_registered_engine_library_rejects_missing_wrong_or_ambiguous_retained_target(self):
        from unittest.mock import patch
        root={"file":"tests/webagent_v3-0123456789abcdef","target_name":"webagent-v3","source_path":"/build/src/main.rs","kind":["bin"],"package_id":"path+file:///build#webagent-v3@0.1.0"}
        library={"file":"tests/webagent_engine-fedcba9876543210","target_name":"webagent_engine","source_path":"/build/crates/modules/engine/src/lib.rs","kind":["lib"],"package_id":"path+file:///build/crates/modules/engine#webagent-engine@0.1.0"}
        for rows in [[],[{**library,"kind":["bin"]}],[{**library,"package_id":"path+file:///build/crates/foreign#webagent-engine@0.1.0"}],[library,dict(library)]]:
            self.calls=[]
            with patch.object(self.worker,"test_manifest",return_value={"tests":[root,*rows]}):
                with self.assertRaisesRegex(ValueError,"Registered retained host test binary unavailable"):self.worker.focused_tests(self.job,self.source/"v3",self.output,retained=self.output/"artifacts")
            self.assertEqual(len(self.calls),1)
            self.assertEqual(self.job["focused_verification"]["status"],"failed")

    def test_registered_engine_library_rejects_zero_matches(self):
        def phase(*args):
            self.calls.append(args)
            return "test result: ok. 0 passed; 0 failed" if "--lib" in args[5] else "test result: ok. 1 passed; 0 failed"
        self.worker.phase=phase
        with self.assertRaisesRegex(ValueError,"Zero matched assertions"):self.run_focus()
        self.assertEqual(len(self.calls),2)
        self.assertEqual(self.job["focused_verification"]["runs"][-1]["package"],"webagent-engine")

    def focus_package(self,rows):
        from unittest.mock import patch
        import json
        identity="path+file:///build/crates/modules/accounts/host#webagent-accounts-host@0.1.0"
        (self.output/"dependency-metadata.json").write_text(json.dumps({"packages":[{"source":None,"name":"webagent-accounts-host","id":identity,"manifest_path":"/build/crates/modules/accounts/host/Cargo.toml"}]}))
        self.job["changed_paths"]=["v3/crates/modules/accounts/host/src/lib.rs"]
        manifest={"tests":[*({"file":"tests/"+name,"target_name":"t","source_path":"/build/x.rs","kind":["test"],"package_id":identity}for name in rows),
            {"file":"tests/webagent_chat-0123456789abcdef","target_name":"webagent_chat","source_path":"/build/crates/modules/chat/src/lib.rs","kind":["lib"],"package_id":"path+file:///build/crates/modules/chat#webagent-chat@0.1.0"}]}
        with patch.object(self.worker,"test_manifest",return_value=manifest):self.worker.focused_tests(self.job,self.source/"v3",self.output,fresh_tests=self.output/"artifacts")
        return self.job["focused_verification"]["runs"][0]
    def test_fresh_focused_package_runs_workspace_test_binaries_without_a_feature_variant_compile(self):
        run=self.focus_package(["webagent_accounts_host-fedcba9876543210","store-0123456789abcdef"])
        self.assertEqual(len(self.calls),1);argv=self.calls[0][5]
        self.assertNotIn("cargo",argv);self.assertEqual(argv[:2],["sh","-c"])
        self.assertEqual(argv[3:],["/build/crates/modules/accounts/host","/output/artifacts/tests/store-0123456789abcdef","/output/artifacts/tests/webagent_accounts_host-fedcba9876543210"])
        self.assertEqual((run["recipe"],run["reuse"],run["binaries"],run["status"]),("engine:rust1.90:focused-v3:webagent-accounts-host","workspace_test_binaries",2,"passed"))
    def test_fresh_focused_package_without_retained_binaries_keeps_cargo_test(self):
        run=self.focus_package([])
        self.assertEqual(self.calls[0][5],["cargo","test","--locked","--offline","-p","webagent-accounts-host","--","--test-threads=1"])
        self.assertEqual(run["recipe"],"engine:rust1.90:focused-v2:webagent-accounts-host");self.assertNotIn("reuse",run)
    def test_package_replay_runs_each_binary_in_the_package_directory_and_stops_at_failure(self):
        import subprocess,os
        # The check sandbox mounts /tmp noexec; run the scripts from the first writable folder that allows execution.
        homes=[tempfile.gettempdir(),str(Path(__file__).resolve().parent),"/dev/shm","/var/tmp",os.path.expanduser("~")]
        home=next((h for h in homes if os.path.isdir(h)and os.access(h,os.W_OK)and not os.statvfs(h).f_flag&getattr(os,"ST_NOEXEC",8)),None)
        if home is None:self.skipTest("no writable folder allows execution here: "+", ".join(homes))
        with tempfile.TemporaryDirectory(dir=home)as directory:
            folder=Path(directory);record=folder/"record"
            for name,status in (("a",0),("b",3),("c",0)):
                script=folder/name;script.write_text("#!/bin/sh\necho "+name+" \"$PWD\" \"$@\" >> "+str(record)+"\nexit "+str(status)+"\n");script.chmod(0o755)
            result=subprocess.run(module.Executor.package_replay_argv(directory,[str(folder/name)for name in "abc"]),env={"PATH":"/usr/bin:/bin"},capture_output=True)
            self.assertEqual(result.returncode,3)
            self.assertEqual(record.read_text().split("\n"),["a "+directory+" --test-threads=1","b "+directory+" --test-threads=1",""])

    def test_invalid_retained_manifest_is_not_left_running(self):
        from unittest.mock import patch
        with patch.object(self.worker,"test_manifest",side_effect=ValueError("Invalid retained manifest")):
            with self.assertRaisesRegex(ValueError,"Invalid retained manifest"):self.worker.focused_tests(self.job,self.source/"v3",self.output,retained=self.output/"artifacts")
        self.assertEqual(self.job["focused_verification"]["status"],"failed");self.assertFalse(self.calls)

class CheckTestBudgetTests(unittest.TestCase):
    def test_slow_compile_leaves_the_test_run_half_the_budget_and_a_lease_to_match(self):
        from unittest.mock import Mock,patch
        with tempfile.TemporaryDirectory() as directory:
            runner=Mock();runner.execution_application_blob=lambda blob:blob;runner.execution_source_digest=lambda source:"same"
            worker=module.Executor(runner,None,{"state_root":directory})
            clock=[1000.0];budgets=[]
            def phase(job,phase,kind,*args):
                budgets.append((phase,args[-1]))
                if phase=="compile_test":clock[0]+=700  # longer than the whole 600 s check budget
                return ""
            worker.phase=phase;worker.dependencies=Mock(return_value="")
            worker.verification_binding=Mock(return_value={});worker.cached_check_result=Mock(return_value=(None,None))
            worker.record_check_result=Mock()
            # A filtered test check (an unfiltered one is evidence_test, tests/test_evidence_checks.py).
            job={"job_id":str(uuid.uuid4()),"lease_until":module.time.time()+10,"test_filter":"x"}
            with patch.object(module.time,"monotonic",side_effect=lambda:clock[0]):
                worker.check(job,b"snapshot","test",600,lambda source,blob:None)
            self.assertEqual(budgets[-1],("test",300))
            self.assertGreater(job["lease_until"],module.time.time()+300)

class CheckDependencyFetchTests(unittest.TestCase):
    def test_an_operator_check_fetches_on_a_miss_and_an_in_app_check_does_not(self):
        """12-20 root-split-box check 14ae4859 failed in 0.3 min on a dependency cache miss and sent its session to
        the operator; a check the local operator runs now runs the locked download step itself."""
        from unittest.mock import Mock
        # (A full check=test now runs evidence_test after this same dependency step; crate covers a second path.)
        for allowed,task in ((True,"check"),(False,"check"),(True,"clippy"),(None,"crate")):
            with self.subTest(allowed=allowed,task=task),tempfile.TemporaryDirectory() as directory:
                runner=Mock();runner.execution_application_blob=lambda blob:blob;runner.execution_source_digest=lambda source:"same"
                worker=module.Executor(runner,None,{"state_root":directory})
                worker.phase=Mock(return_value="");worker.dependencies=Mock(return_value="")
                worker.verification_binding=Mock(return_value={});worker.cached_check_result=Mock(return_value=(None,None))
                worker.record_check_result=Mock()
                job={"job_id":str(uuid.uuid4()),"lease_until":module.time.time()+10,"lint_paths":["src/main.rs"],
                     **({"dependency_fetch_allowed":allowed}if allowed is not None else{})}
                worker.check(job,b"snapshot",task,600,lambda source,blob:None)
                self.assertEqual(worker.dependencies.call_args.kwargs["prepare"],allowed is True)
        # The broker sets the flag only for the local operator with enforced resources (as check=dependencies requires).
        host=(Path(module.__file__).with_name("host.py")).read_text()
        self.assertIn('"dependency_fetch_allowed":bool(trusted.get("local_caller")and self.resources.enabled)',host)

class RetryFailedFirstTests(unittest.TestCase):
    def test_the_suite_runs_last_failed_tests_first_and_then_unchanged(self):
        """R1 (12-20): a retry of a failed release runs the tests that failed last time first, then the full suite."""
        run=[{"file":"tests/a-0123456789abcdef","directory":"/build/crates/a"}]
        plain=module.Executor.suite_script(run,[],"--test-threads=8")
        first=module.Executor.suite_script(run,[],"--test-threads=8",["m::tests::x"])
        self.assertEqual(plain,module.Executor.suite_script(run,[],"--test-threads=8",[]))
        lines=first[2].split("\n")
        self.assertTrue(lines[2].startswith("retry_first() "));self.assertEqual(lines[3],"retry_first m::tests::x")
        # Everything after the first block is the unchanged suite; no first-block line counts as a suite step.
        self.assertEqual([l for l in lines if module.Executor.suite_step(l)],[l for l in plain[2].split("\n")if module.Executor.suite_step(l)])
        self.assertEqual(module.retry_first_tests({"retry_failed_first":{"rust":["m::x","v3/ui/a.test.mjs","bad name;rm"]}}),["m::x"])
        self.assertEqual(module.retry_first_tests({}),[])

class ExecutionObservationProbeTests(unittest.TestCase):
    def test_probe_is_fixed_source_free_and_has_no_application_mount(self):
        from unittest.mock import Mock
        with tempfile.TemporaryDirectory() as directory:
            worker=module.Executor(None,None,{"state_root":directory})
            worker.phase=Mock(return_value="fixed proof")
            job={"job_id":str(uuid.uuid4()),"check_task":"execution_probe"}
            self.assertEqual(worker.probe(job),"fixed proof")
            args=worker.phase.call_args.args
            self.assertEqual(args[1:3],("test","test"))
            self.assertEqual(list(args[3].iterdir()),[])
            self.assertEqual(args[6],"resource:execution-probe-v1")
            self.assertIn("rustc --test /output/observation.rs",args[5][2])
            self.assertIn("--test-threads=1",args[5][2])
            self.assertNotIn("/build/",args[5][2])
            self.assertLessEqual(args[7],90)

class DependencySnapshotTests(unittest.TestCase):
    """Compiled third-party objects come only from stubbed workspaces and reach jobs as verified copies."""
    def setUp(self):
        import contextlib,json
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name)
        self.source=self.root/"source";(self.source/"src").mkdir(parents=True);(self.source/"crates/chat/src").mkdir(parents=True)
        (self.source/"Cargo.toml").write_text('[package]\nname="webagent-v3"\n[workspace]\nmembers=["crates/chat"]\n')
        (self.source/"Cargo.lock").write_text("version = 4\n");(self.source/"crates/chat/Cargo.toml").write_text('[package]\nname="webagent-chat"\n')
        (self.source/"src/main.rs").write_text("fn main(){task_code()}");(self.source/"crates/chat/src/lib.rs").write_text("pub fn task_code(){}")
        self.runner=types.SimpleNamespace(compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},plugin_build_lock=lambda name:contextlib.nullcontext())
        self.worker=module.Executor(self.runner,None,{"state_root":str(self.root/"state"),"scheduler":{"disk_min_free_bytes":0}})
        headroom=unittest.mock.patch.object(module,"SNAPSHOT_HEADROOM",0);headroom.start();self.addCleanup(headroom.stop)
        binding=self.worker.dependency_binding(self.source)
        registry=self.root/"state/cargo-dependencies"/hashlib.sha256(json.dumps(binding,sort_keys=True).encode()).hexdigest()/"cargo/registry"
        registry.mkdir(parents=True);(registry/"serde.crate").write_bytes(b"locked")
        self.members=[("webagent-v3",[("webagent-v3",["bin"],"/build/src/main.rs"),("build-script-build",["custom-build"],"/build/build.rs")]),
            ("webagent-chat",[("webagent_chat",["lib"],"/build/crates/chat/src/lib.rs"),("flow",["test"],"/build/crates/chat/tests/flow.rs")])]
        self.calls=[];self.leftover=False
    def tearDown(self):
        self.temp.cleanup()
    def metadata(self,output,members=None):
        import json
        packages=[{"id":name+" 0.1.0","name":name,"targets":[{"name":label,"kind":kind,"src_path":path}for label,kind,path in targets]}for name,targets in members or self.members]
        packages.append({"id":"serde 1.0","name":"serde","targets":[{"name":"serde","kind":["lib"],"src_path":"/output/cargo/registry/src/serde/lib.rs"}]})
        output.mkdir(parents=True,exist_ok=True)
        (output/"dependency-metadata.json").write_text(json.dumps({"workspace_members":[p["id"]for p in packages if p["name"]!="serde"],"packages":packages}))
        return output
    def phase(self,job,phase,kind,source,output,argv,profile,timeout=3600,network=False):
        self.calls.append((phase,kind,source,argv[-1]))
        self.assertEqual((source/"src/main.rs").read_text(),"#![allow(warnings)]\nfn main(){}\n")
        self.assertEqual((source/"crates/chat/src/lib.rs").read_text(),"#![allow(warnings)]\n")
        self.assertTrue((output/"cargo/registry/serde.crate").is_file())
        deps=output/"target/release/deps";deps.mkdir(parents=True);(deps/"libserde-0123.rlib").write_bytes(b"third party")
        fingerprint=output/"target/debug/.fingerprint/serde-4567";fingerprint.mkdir(parents=True);(fingerprint/"lib-serde").write_text("x")
        if self.leftover:(deps/"libwebagent_chat-89ab.rlib").write_bytes(b"stub")
        return "built\n"
    def run_job(self):
        job={"job_id":str(uuid.uuid4())};output=self.metadata(self.root/uuid.uuid4().hex)
        self.worker.phase=self.phase
        log=self.worker.dependency_snapshot(job,self.source,output)
        return job,output,log
    def test_stub_replaces_every_workspace_target_and_copies_exact_manifests(self):
        stub=self.root/"stub";stub.mkdir()
        names,packages=self.worker.snapshot_stub(self.source,self.metadata(self.root/"meta")/"dependency-metadata.json",stub)
        self.assertEqual(packages,["webagent-chat","webagent-v3"])
        self.assertIn("flow",names);self.assertIn("webagent_chat",names)
        self.assertEqual((stub/"Cargo.toml").read_bytes(),(self.source/"Cargo.toml").read_bytes())
        self.assertEqual((stub/"build.rs").read_text(),"#![allow(warnings)]\nfn main(){}\n")
        self.assertNotIn("task_code",(stub/"crates/chat/src/lib.rs").read_text())
    def test_stub_rejects_targets_outside_the_workspace(self):
        for path in ("/build/../escape.rs","/etc/escape.rs","/build/Cargo.toml","/build/src/../../x.rs"):
            stub=self.root/uuid.uuid4().hex;stub.mkdir()
            with self.assertRaises(ValueError):
                self.worker.snapshot_stub(self.source,self.metadata(self.root/uuid.uuid4().hex,[("webagent-v3",[("webagent-v3",["bin"],path)])])/"dependency-metadata.json",stub)
    def test_leftovers_name_stub_products_and_ignore_third_party(self):
        target=self.root/"target"
        for name in ("debug/.fingerprint/webagent-v3-0011","release/deps/libwebagent_chat-22.rlib","debug/webagent-v3","release/deps/serde-33.d","debug/build/libsqlite3-sys-44"):
            path=target/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text("x")
        self.assertEqual(self.worker.snapshot_leftovers(target,["webagent-v3","webagent_chat"]),
            ["debug/.fingerprint/webagent-v3-0011","debug/webagent-v3","release/deps/libwebagent_chat-22.rlib"])
    def test_prepared_snapshot_is_reused_as_a_verified_private_copy(self):
        job,output,log=self.run_job()
        self.assertEqual(job["dependency_snapshot"]["decision"],"prepared");self.assertEqual(len(self.calls),1)
        phase,kind,_,script=self.calls[0]
        self.assertEqual((phase,kind),("dependency","engine"))
        self.assertIn("cargo clean --release --locked --offline -p webagent-chat -p webagent-v3",script)
        self.assertEqual((output/"target/release/deps/libserde-0123.rlib").read_bytes(),b"third party")
        second,copy,_=self.run_job()
        self.assertEqual(second["dependency_snapshot"]["decision"],"hit");self.assertEqual(len(self.calls),1)
        self.assertEqual(self.worker.artifact_hashes(copy/"target"),self.worker.artifact_hashes(output/"target"))
        (copy/"target/release/deps/libserde-0123.rlib").write_bytes(b"poisoned private copy")
        third,fresh,_=self.run_job()
        self.assertEqual(third["dependency_snapshot"]["decision"],"hit")
        self.assertEqual((fresh/"target/release/deps/libserde-0123.rlib").read_bytes(),b"third party")
    def test_changed_shared_snapshot_or_surviving_stub_leaves_cold_target(self):
        self.leftover=True
        job,output,log=self.run_job()
        self.assertEqual(job["dependency_snapshot"]["decision"],"unavailable");self.assertFalse((output/"target").exists())
        self.assertEqual([p for p in (self.root/"state/compiled-dependencies").iterdir()],[])
        self.leftover=False;self.run_job()
        shared=next((self.root/"state/compiled-dependencies").iterdir())
        (shared/"target/release/deps/libserde-0123.rlib").write_bytes(b"tampered")
        job,output,log=self.run_job()
        self.assertEqual(job["dependency_snapshot"]["decision"],"unavailable");self.assertFalse((output/"target").exists())
    def test_failed_stub_compile_keeps_the_end_of_its_output(self):
        def failed(*args,**kwargs):raise RuntimeError("fixed command failed: "+"   Compiling crate v1.0.0\n"*200+"error: could not compile `fixture` (lib)")
        self.worker.phase=failed
        job={"job_id":str(uuid.uuid4())};log=self.worker.dependency_snapshot(job,self.source,self.metadata(self.root/uuid.uuid4().hex))
        self.assertEqual(job["dependency_snapshot"]["decision"],"unavailable")
        self.assertTrue(job["dependency_snapshot"]["detail"].endswith("could not compile `fixture` (lib)"))
        self.assertLessEqual(len(job["dependency_snapshot"]["detail"]),2000);self.assertIn("could not compile",log)
    def test_the_dev_boundary_feature_joins_the_live_compiles_only_when_declared(self):
        """12-20 root-boxing: dev live compiles add webagent-v3/dev-boundaries once the root declares it; stable never;
        the core-features check stays without it. Until declared, every recipe and key stays byte-identical."""
        live=module.Executor.live_recipe
        self.assertEqual(self.worker.snapshot_binding(self.source)["compiles"],[module.SNAPSHOT_COMPILES,live()])
        self.assertNotIn("dev-boundaries",live(True,boundaries=True)[2]);self.assertNotIn("dev-boundaries",module.CORE_CHECK)
        before=self.worker.snapshot_binding(self.source)
        (self.source/"Cargo.toml").write_text('[package]\nname="webagent-v3"\n[features]\ndefault=["dev-boundaries"]\ndev-boundaries=[]\n[workspace]\nmembers=["crates/chat"]\n')
        self.assertTrue(module.declared_feature(self.source,"dev-boundaries"))
        after=self.worker.snapshot_binding(self.source)
        self.assertNotEqual(before,after)
        self.assertTrue(after["compiles"][0].endswith("--features webagent-v3/live-context,webagent-v3/dev-boundaries"))
        self.assertIn("--features webagent-v3/live-context,webagent-v3/dev-boundaries",after["compiles"][1][2])
        self.assertFalse(module.declared_feature(self.root/"missing","dev-boundaries"))
    def test_changed_lockfile_selects_a_new_snapshot_and_cancellation_propagates(self):
        self.run_job()
        # 12-20: a member-only lock change (a moved file, a new workspace crate) keeps the third-party key and hits.
        (self.source/"Cargo.lock").write_text('version = 4\n\n[[package]]\nname = "webagent-new"\nversion = "0.1.0"\n')
        (self.source/"crates/new").mkdir(parents=True);(self.source/"crates/new/Cargo.toml").write_text('[package]\nname="webagent-new"\n')
        job,output,_=self.run_job()
        self.assertEqual(job["dependency_snapshot"]["decision"],"hit")
        # A crates.io entry changed: a new snapshot key (here without verified downloads, so cold).
        (self.source/"Cargo.lock").write_text('version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.1"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n')
        job,output,_=self.run_job()
        self.assertEqual(job["dependency_snapshot"]["decision"],"unavailable")
        self.assertIn("Verified downloads unavailable",job["dependency_snapshot"]["detail"])
        def cancelled(*args,**kwargs):raise PermissionError("cancelled")
        self.worker.dependency_binding=cancelled
        with self.assertRaises(PermissionError):self.worker.dependency_snapshot({"job_id":"x"},self.source,self.metadata(self.root/"c"))
class WorkspaceSnapshotTests(unittest.TestCase):
    """Module crate objects are reused only from stub-root snapshots and only for unchanged sources."""
    def setUp(self):
        import contextlib,json
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name)
        self.source=self.root/"source";(self.source/"src").mkdir(parents=True);(self.source/"crates/chat/src").mkdir(parents=True)
        (self.source/"Cargo.toml").write_text('[package]\nname="webagent-v3"\n');(self.source/"Cargo.lock").write_text("version = 4\n")
        (self.source/"build.rs").write_text("fn main(){task_build_script()}");(self.source/"src/main.rs").write_text("fn main(){task_code()}")
        (self.source/"crates/chat/Cargo.toml").write_text('[package]\nname="webagent-chat"\n');(self.source/"crates/chat/src/lib.rs").write_text("pub fn chat(){}")
        self.runner=types.SimpleNamespace(compiler_runtime=lambda *args:{"image":"sha256:"+"7"*64},plugin_build_lock=lambda name:contextlib.nullcontext())
        self.worker=module.Executor(self.runner,None,{"state_root":str(self.root/"state"),"scheduler":{"disk_min_free_bytes":0}})
        headroom=unittest.mock.patch.object(module,"SNAPSHOT_HEADROOM",0);headroom.start();self.addCleanup(headroom.stop)
        downloads=self.root/"state/cargo-dependencies"/("d"*64)/"cargo/registry";downloads.mkdir(parents=True);(downloads/"serde.crate").write_bytes(b"locked")
        self.calls=[];self.leftover=False;self.chat_build=False
    def tearDown(self):self.temp.cleanup()
    def metadata(self,output,module_build=False):
        import json
        chat=[{"name":"webagent_chat","kind":["lib"],"src_path":"/build/crates/chat/src/lib.rs"}]+([{"name":"build-script-build","kind":["custom-build"],"src_path":"/build/crates/chat/build.rs"}]if module_build else[])
        packages=[{"id":"root","name":"webagent-v3","targets":[{"name":"webagent-v3","kind":["bin"],"src_path":"/build/src/main.rs"},{"name":"build-script-build","kind":["custom-build"],"src_path":"/build/build.rs"}]},
                  {"id":"chat","name":"webagent-chat","targets":chat}]
        (output/"dependency-metadata.json").write_text(json.dumps({"workspace_members":["root","chat"],"packages":packages}))
    def phase(self,job,phase,kind,source,output,argv,profile,timeout=3600,network=False):
        self.calls.append(profile)
        self.assertEqual((source/"src/main.rs").read_text(),"#![allow(warnings)]\nfn main(){}\n")
        self.assertEqual((source/"build.rs").read_text(),"#![allow(warnings)]\nfn main(){}\n")
        self.assertNotEqual((source/"crates/chat/src/lib.rs").read_text()[:2],"#!")
        self.chat_frozen=(source/"crates/chat/src/lib.rs").stat().st_mtime==module.FROZEN_MTIME
        self.assertTrue((output/"target/release/deps/libserde.rlib").is_file())
        deps=output/"target/release/deps";(deps/"libwebagent_chat-1.rlib").write_bytes((source/"crates/chat/src/lib.rs").read_bytes())
        if self.leftover:(deps/"webagent_v3-2").write_bytes(b"stub root")
        return "built\n"
    def run_job(self,module_build=False):
        output=self.root/uuid.uuid4().hex;deps=output/"target/release/deps";deps.mkdir(parents=True);(deps/"libserde.rlib").write_bytes(b"third party")
        self.metadata(output,module_build)
        job={"job_id":str(uuid.uuid4()),"dependency_snapshot":{"decision":"hit","key":"k"*64,"downloads":"d"*64}}
        self.worker.phase=self.phase
        self.worker.workspace_snapshot(job,self.source,output)
        return job,output
    def test_only_root_targets_are_stubbed_and_module_build_scripts_refuse(self):
        stub=self.root/"stub";output=self.root/"meta";output.mkdir();self.metadata(output)
        names,hashes=self.worker.workspace_stub(self.source,output/"dependency-metadata.json",stub)
        self.assertEqual(names,["build-script-build","webagent-v3"])
        self.assertEqual((stub/"crates/chat/src/lib.rs").read_text(),"pub fn chat(){}")
        self.assertNotIn("task_code",(stub/"src/main.rs").read_text())
        self.assertEqual(hashes["src/main.rs"],hashlib.sha256(b"fn main(){task_code()}").hexdigest())
        job,_=self.run_job(module_build=True)
        self.assertEqual(job["workspace_snapshot"]["decision"],"unavailable");self.assertIn("build-script-free",job["workspace_snapshot"]["detail"])
    def test_root_leftovers_ignore_module_crates_sharing_a_root_binary_name(self):
        target=self.root/"target"
        for name in ("debug/.fingerprint/webagent-diagnostics-313d","debug/deps/libwebagent_diagnostics-313d.rlib","debug/deps/webagent_diagnostics-313d.d",
                     "debug/deps/libwebagent_diagnostics-313d.rmeta","debug/.fingerprint/webagent-chat-1"):
            path=target/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text("module")
        names=["build-script-build","webagent-diagnostics","webagent-v3"]
        self.assertEqual(self.worker.root_leftovers(target,names),[])
        for name in ("debug/.fingerprint/webagent-v3-9","release/build/webagent-v3-8","debug/deps/webagent_diagnostics-77","debug/deps/webagent_diagnostics-77.d","debug/webagent-diagnostics","release/deps/webagent_v3-5"):
            path=target/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text("root")
        self.assertEqual(self.worker.root_leftovers(target,names),["debug/.fingerprint/webagent-v3-9","debug/deps/webagent_diagnostics-77","debug/deps/webagent_diagnostics-77.d",
                                                                     "debug/webagent-diagnostics","release/build/webagent-v3-8","release/deps/webagent_v3-5"])
    def test_freshen_freezes_only_unchanged_files(self):
        hashes={"src/main.rs":hashlib.sha256(b"fn main(){task_code()}").hexdigest(),"crates/chat/src/lib.rs":"0"*64}
        self.assertEqual(self.worker.freshen(self.source,hashes),1)
        self.assertEqual((self.source/"src/main.rs").stat().st_mtime,module.FROZEN_MTIME)
        self.assertNotEqual((self.source/"crates/chat/src/lib.rs").stat().st_mtime,module.FROZEN_MTIME)
    def test_prepare_then_hit_then_reseed_after_a_module_change(self):
        job,output=self.run_job()
        self.assertEqual(job["workspace_snapshot"]["decision"],"prepared");self.assertEqual(len(self.calls),1)
        self.assertEqual((output/"target/release/deps/libwebagent_chat-1.rlib").read_bytes(),b"pub fn chat(){}")
        self.assertEqual((self.source/"crates/chat/src/lib.rs").stat().st_mtime,module.FROZEN_MTIME)
        job,output=self.run_job()
        self.assertEqual((job["workspace_snapshot"]["decision"],len(self.calls)),("hit",1))
        (self.source/"crates/chat/src/lib.rs").write_text("pub fn chat(){changed()}")
        job,output=self.run_job()
        self.assertEqual((job["workspace_snapshot"]["decision"],len(self.calls)),("prepared",2))
        self.assertFalse(self.chat_frozen)
        self.assertEqual((output/"target/release/deps/libwebagent_chat-1.rlib").read_bytes(),b"pub fn chat(){changed()}")
    def test_surviving_root_objects_or_tampering_keep_the_dependency_target(self):
        self.leftover=True
        job,output=self.run_job()
        self.assertEqual(job["workspace_snapshot"]["decision"],"unavailable")
        self.assertEqual(sorted(p.name for p in (output/"target/release/deps").iterdir()),["libserde.rlib"])
        self.leftover=False;self.run_job()
        shared=next(p for p in (self.root/"state/compiled-workspace"/("k"*64)).iterdir()if len(p.name)==64)
        (shared/"target/release/deps/libwebagent_chat-1.rlib").write_bytes(b"tampered")
        job,output=self.run_job()
        self.assertEqual(job["workspace_snapshot"]["decision"],"unavailable")
        self.assertEqual(sorted(p.name for p in (output/"target/release/deps").iterdir()),["libserde.rlib"])
    def test_cancellation_propagates_and_missing_dependency_snapshot_skips(self):
        job={"job_id":"x","dependency_snapshot":{"decision":"unavailable"}}
        self.worker.workspace_snapshot(job,self.source,self.root)
        self.assertEqual(job["workspace_snapshot"]["decision"],"skipped")
        def cancelled(*args,**kwargs):raise PermissionError("cancelled")
        self.worker.workspace_stub=cancelled
        output=self.root/"c";output.mkdir();self.metadata(output)
        with self.assertRaises(PermissionError):
            self.worker.workspace_snapshot({"job_id":"y","dependency_snapshot":{"decision":"hit","key":"k"*64,"downloads":"d"*64}},self.source,output)
class TimingDataTests(unittest.TestCase):
    """The data kept to explain a slow build: compile units, processor limits and what else was running."""
    def test_a_step_finished_after_a_reboot_is_kept_over_older_ones(self):
        loaded=importlib.util.spec_from_file_location("history_resources",Path(__file__).parents[1]/"build-service/resources.py")
        resources=importlib.util.module_from_spec(loaded);loaded.loader.exec_module(resources)
        with tempfile.TemporaryDirectory()as temp:
            held=resources.Resources(Path(temp),types.SimpleNamespace(),{},clock=lambda:5.0,sampler=lambda:{})
            held.rows={"old%d"%i:{"state":"finished","finished":1000.0+i,"started_at":100.0+i}for i in range(64)}
            held.rows["new"]={"state":"running","started_at":900.0,"profile":"p","paused_at":None,"paused_seconds":0,"metrics":{}}
            held.finish("new",True)
            self.assertIn("new",held.rows);self.assertNotIn("old0",held.rows);self.assertEqual(len(held.rows),64)
    def test_a_timing_report_is_summarised_before_it_is_pruned(self):
        with tempfile.TemporaryDirectory()as temp:
            path=Path(temp)/"compile_release-1.html"
            path.write_text('<td>Fresh units:</td><td>369</td>\n<td>Dirty units:</td><td>44</td>\n<td>Total units:</td><td>413</td>\n'
                '<td>Max concurrency:</td><td>10 (jobs=10 ncpu=1)</td>\n<td>Total time:</td><td>633.6s</td>\n'
                'const UNIT_DATA = [{"name":"a","target":"","duration":2.0},{"name":"b","target":" (bin)","duration":9.04}];\n')
            self.assertEqual(module.timing_summary(path),{"fresh":369,"dirty":44,"total":413,
                "concurrency":"10 (jobs=10 ncpu=1)","time":"633.6s","slowest":[["b (bin)",9.0],["a",2.0]]})
            self.assertEqual(module.timing_summary(Path(temp)/"missing.html"),{})
    def test_processor_time_counts_only_this_steps_containers(self):
        loaded=importlib.util.spec_from_file_location("usage_resources",Path(__file__).parents[1]/"build-service/resources.py")
        resources=importlib.util.module_from_spec(loaded);loaded.loader.exec_module(resources)
        with tempfile.TemporaryDirectory()as temp:
            held=resources.Resources(Path(temp),None,{},sampler=lambda:{})
            row=lambda job,phase,at,usec:{"job_id":job,"phase":phase,"started_at":at,"metrics":{"cpu_usec":usec}}
            held.rows={"a":row("j","test",100.0,2500000),"b":row("j","test",101.0,1500000),"old":row("j","test",10.0,9000000),
                       "other":row("k","test",100.0,9000000),"step":row("j","compile_test",100.0,9000000),
                       "none":{"job_id":"j","phase":"test","started_at":100.0,"metrics":{}}}
            self.assertEqual(held.cpu_used("j","test",100.0),4.0)
    def test_load_and_processor_limits_name_only_this_step(self):
        loaded=importlib.util.spec_from_file_location("timing_resources",Path(__file__).parents[1]/"build-service/resources.py")
        resources=importlib.util.module_from_spec(loaded);loaded.loader.exec_module(resources)
        with tempfile.TemporaryDirectory()as temp:
            held=resources.Resources(Path(temp),None,{},sampler=lambda:{"available":5,"pressure":{"cpu":1.0,"io":2.0,"memory":0.0}})
            held.rows={"n":{"job_id":"j"*36,"phase":"compile_release","state":"running","cpu_millis":10000,
                            "cpu_history":[{"at":50.0,"millis":1},{"at":100.0,"millis":100},{"at":104.5,"millis":10000}]}}
            self.assertEqual(held.cpu_limits("j"*36,"compile_release",100.0),[[0,100],[4.5,10000]])
            self.assertEqual(held.cpu_limits("j"*36,"test",100.0),[])
            load=held.load_snapshot()
            self.assertEqual((load["cpu_psi"],load["io_psi"],load["available"],load["phases"]),(1.0,2.0,5,["jjjjjjjj:compile_release:10000"]))
if __name__=="__main__":unittest.main()
