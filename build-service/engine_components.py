"""Fixed engine component compilation and generation-local executable sealing.

Manifests describe build inputs; they cannot add host authority or choose commands.
"""
import hashlib,json,os,re,shutil,tomllib
from pathlib import Path
ROOT="v3/plugins/engine/"
ID="context-assembly"
BINARY="webagent-context-service"
SOURCE_INPUTS=["crates/context-service","crates/context-assembly","crates/context-contracts","Cargo.toml","Cargo.lock"]

# Fixed operation/interface versions preserve independent implementation upgrades.
# Module services (group "module") share this lane: a change inside one compiles,
# tests and publishes only that service, with no app image or global Rust build.
REGISTRY={'boot-supervisor': {'binary': 'webagent-boot-service', 'inputs': ['crates/boot-service', 'crates/boot-supervisor', 'crates/boot-contracts', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'boot.plan', 'limit': 65536, 'timeout': 1000, 'interface_version': 1}, 'context-assembly': {'binary': 'webagent-context-service', 'inputs': ['crates/context-service', 'crates/context-assembly', 'crates/context-contracts', 'Cargo.toml', 'Cargo.lock'], 'operation': 'context.prepare', 'limit': 16777216, 'timeout': 30000, 'interface_version': 2}, 'background-dispatch': {'binary': 'webagent-background-service', 'inputs': ['crates/background-service', 'crates/background-dispatch', 'crates/background-contracts', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'background.plan', 'limit': 65536, 'timeout': 1000, 'interface_version': 1}, 'context-assets': {'binary': 'webagent-assets-service', 'inputs': ['crates/assets-service', 'crates/context-assets', 'crates/assets-contracts', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'assets.plan', 'limit': 16777216, 'timeout': 30000, 'interface_version': 1}, 'capability-context': {'binary': 'webagent-capability-service', 'inputs': ['crates/capability-service', 'crates/capability-context', 'crates/capability-contracts', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'capability.prepare', 'limit': 16777216, 'timeout': 30000, 'interface_version': 1}, 'provider-projection': {'binary': 'webagent-provider-service', 'inputs': ['crates/provider-service', 'crates/provider-projection', 'crates/provider-contracts', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'provider.project', 'limit': 16777216, 'timeout': 30000, 'interface_version': 1}, 'module-toy': {'binary': 'webagent-toy-service', 'inputs': ['crates/module-toy', 'crates/module-service', 'crates/module-interface', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'module.toy', 'limit': 65536, 'timeout': 1000, 'interface_version': 1, 'group': 'module'}, 'usage-reports': {'binary': 'webagent-usage-service', 'inputs': ['crates/usage-service', 'crates/usage-reports', 'crates/modules/usage', 'crates/module-service', 'crates/module-interface', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'usage.reports', 'limit': 16777216, 'timeout': 30000, 'interface_version': 1, 'group': 'module'}, 'model-discovery': {'binary': 'webagent-models-service', 'inputs': ['crates/models-service', 'crates/model-discovery', 'crates/modules/models', 'crates/modules/access', 'crates/modules/accounts', 'crates/modules/configuration', 'crates/provider-contracts', 'crates/context-contracts', 'crates/provider-projection', 'crates/module-service', 'crates/module-interface', 'crates/engine-service', 'Cargo.toml', 'Cargo.lock'], 'operation': 'models.discovery', 'limit': 16777216, 'timeout': 30000, 'interface_version': 1, 'group': 'module'}}

def descriptor(path):
    """Validate the registered engine interface before building or replacing its artifact."""
    if path.is_symlink()or not path.is_file()or path.stat().st_size>65536:raise ValueError("Engine descriptor identity")
    value=json.loads(path.read_bytes())
    identity=value.get("id");registered=REGISTRY.get(identity)
    if registered is None:raise ValueError("Unsupported engine identity")
    binary=registered["binary"]
    interface=value.get("interface_version")
    if interface not in ((1,2)if identity in {"background-dispatch","context-assembly"}else(1,)):raise ValueError("Unsupported engine interface")
    expected={"schema_version":1,"id":identity,"group":registered.get("group","engine-loop"),"interface_version":interface,"operation":registered["operation"],"modes":["live","linked"],"runtime_requirements":[],"executable":"artifact/"+binary}
    if set(value)-set(expected)-{"implementation_version","build","limits","artifact_sha256"}or type(value.get("schema_version"))is not int or type(value.get("interface_version"))is not int:raise ValueError("Engine contract fields")
    if any(value.get(k)!=v for k,v in expected.items()):raise ValueError("Unsupported engine contract")
    if not isinstance(value.get("implementation_version"),str)or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+",value["implementation_version"]):raise ValueError("Engine implementation version")
    if value.get("build")!={"package":binary,"source_inputs":registered["inputs"],"toolchain":"1.99.1","features":[],"runtime_assets":[]}:raise ValueError("Unsupported engine build recipe")
    if value.get("limits")!={"max_request_bytes":registered["limit"],"max_response_bytes":registered["limit"],"timeout_ms":registered["timeout"],"max_concurrency":1}:raise ValueError("Unsupported engine limits")
    if any(type(number)is not int for number in value["limits"].values()):raise ValueError("Engine limit types")
    return value

def package_path(path,entries):
    """Only registered engine sources qualify; missing manifests support deliberate removal."""
    if path==ROOT+"catalog.json":return True
    for identity,registered in REGISTRY.items():
        if path.startswith(ROOT+identity+"/"):return True
        if any(path=="v3/"+name or path.startswith("v3/"+name+"/")and not nested_package(path,name,entries)
            for name in registered["inputs"]if name.startswith("crates/")):return True
    return False

def nested_package(path,name,entries):
    """Whether path lies in a package nested inside input `name`; that crate is not part of this input."""
    parts=path[len("v3/"+name+"/"):].split("/")[:-1]
    return any("v3/"+name+"/"+"/".join(parts[:depth])+"/Cargo.toml"in entries for depth in range(1,len(parts)+1))

EMBED=re.compile(r'include_(?:str|bytes)!\(\s*"([^"]+)"\s*\)|concat!\(\s*env!\("CARGO_MANIFEST_DIR"\)\s*,\s*"(/[^"]+)"\s*\)')

def embedded(root,crate,source):
    """config/ files a crate source compiles in (include_str!/include_bytes!, or a
    CARGO_MANIFEST_DIR path): compiler inputs, though the files sit outside the crate.
    Other live settings never enter the closure, so editing them rebuilds nothing."""
    found=set()
    for relative,manifest in EMBED.findall(source.read_text(errors="replace")):
        target=((source.parent/relative)if relative else(crate/manifest.lstrip("/"))).resolve()
        if not target.is_relative_to(root.resolve()):continue
        name=target.relative_to(root.resolve()).as_posix()
        if not name.startswith("config/"):continue
        if target.is_symlink()or not target.is_file()or target.stat().st_size>16*1024*1024:raise ValueError("Embedded engine input must be a bounded regular file")
        found.add(name)
    return found

def closure(root,identity=ID):
    """Expand local Cargo path dependencies, rejecting undeclared outside-workspace inputs."""
    result={"Cargo.toml","Cargo.lock"};pending=[REGISTRY[identity]["inputs"][0]];seen=set()
    while pending:
        name=pending.pop()
        if name in seen:continue
        seen.add(name);folder=root/name
        if not name.startswith("crates/")or not folder.is_dir()or folder.is_symlink():raise ValueError("Confined workspace crate required")
        manifest=folder/"Cargo.toml"
        parsed=tomllib.loads(manifest.read_text())
        if parsed.get("package",{}).get("build"):raise ValueError("Engine build scripts require coordinated recipe review")
        # A nested package (e.g. a module's host crate) is its own crate: it enters only as a path dependency.
        nested=[m.parent for m in folder.rglob("Cargo.toml")if m.parent!=folder]
        for path in folder.rglob("*"):
            if path.is_symlink():raise ValueError("Engine source symlink")
            if any(path.is_relative_to(n)for n in nested):continue
            if path.is_file():
                relative=path.relative_to(root).as_posix()
                if path.stat().st_size>16*1024*1024:raise ValueError("Engine source bound")
                result.add(relative)
                if path.suffix==".rs":result.update(embedded(root,folder,path))
        groups=[parsed.get("dependencies",{}),parsed.get("build-dependencies",{}),parsed.get("dev-dependencies",{})]
        for target in parsed.get("target",{}).values():groups.extend(target.get(k,{})for k in ("dependencies","build-dependencies","dev-dependencies"))
        for group in groups:
            for dependency in group.values():
                if isinstance(dependency,dict)and "path"in dependency:
                    path=(folder/dependency["path"]).resolve()
                    if not path.is_relative_to(root):raise ValueError("Engine dependency escapes workspace")
                    pending.append(path.relative_to(root).as_posix())
                elif isinstance(dependency,dict)and dependency.get("workspace"):raise ValueError("Inherited dependencies require explicit closure support")
    return {name:hashlib.sha256((root/name).read_bytes()).hexdigest()for name in sorted(result)}

# Root package sections that never reach a confined component crate.
ROOT_ONLY_KEYS={"package","dependencies","dev-dependencies","build-dependencies","features","bin","lib","test","bench","example","target","badges","lints"}

def reuse_inputs(root,inputs):
    """Reuse key inputs: the raw root Cargo.toml/Cargo.lock hashes give way to what can affect this closure.

    Cargo.toml keeps workspace settings (except member lists), patch/replace and every
    profile, with per-package profile overrides limited to the closure's packages.
    Cargo.lock keeps the entries reachable from the closure's packages; an ambiguous
    lock reference falls back to the whole file. Source checks still use raw hashes."""
    names=set()
    for name in inputs:
        if name.startswith("crates/")and name.endswith("/Cargo.toml"):
            names.add(tomllib.loads((root/name).read_text()).get("package",{}).get("name"))
    names.discard(None)
    manifest=tomllib.loads((root/"Cargo.toml").read_text())
    effective={key:value for key,value in manifest.items()if key not in ROOT_ONLY_KEYS}
    if "workspace"in effective:
        effective["workspace"]={key:value for key,value in effective["workspace"].items()if key not in {"members","default-members","exclude"}}
    for profile in (effective.get("profile")or{}).values():
        if isinstance(profile,dict)and isinstance(profile.get("package"),dict):
            profile["package"]={key:value for key,value in profile["package"].items()if key=="*"or key in names}
            if not profile["package"]:del profile["package"]
    if "profile"in effective:
        # Components never build with the stable-release profile, so it cannot reach them.
        effective["profile"].pop("stable",None)
        # An empty profile (or profile table) is a no-op for Cargo.
        effective["profile"]={name:value for name,value in effective["profile"].items()if value!={}}
        if not effective["profile"]:del effective["profile"]
    lock=tomllib.loads((root/"Cargo.lock").read_text());packages=lock.get("package",[])
    def resolve(reference):
        parts=reference.split(" ");found=[p for p in packages if p.get("name")==parts[0]and(len(parts)<2 or p.get("version")==parts[1])]
        return found[0]if len(found)==1 else None
    reachable={};pending=[p for p in packages if p.get("name")in names and "source"not in p]
    if len(pending)!=len(names):pending=None
    while pending:
        package=pending.pop();identity=(package["name"],package.get("version"),package.get("source"))
        if identity in reachable:continue
        reachable[identity]=package
        for reference in package.get("dependencies",[]):
            target=resolve(reference)
            if target is None:pending=None;break
            pending.append(target)
    if pending is None:lock_digest=inputs["Cargo.lock"]
    else:lock_digest=hashlib.sha256(json.dumps({"version":lock.get("version"),"packages":[reachable[k]for k in sorted(reachable,key=str)]},sort_keys=True).encode()).hexdigest()
    keyed={name:sha for name,sha in inputs.items()if name not in {"Cargo.toml","Cargo.lock"}}
    keyed["Cargo.toml#component"]=hashlib.sha256(json.dumps(effective,sort_keys=True,default=str).encode()).hexdigest()
    keyed["Cargo.lock#component"]=lock_digest
    return keyed

def build(runner,job_id,root,state,assets,executor,scheduler):
    """Build every installed registered engine component using its fixed closure."""
    outputs=[]
    for identity in REGISTRY:outputs.extend(build_one(runner,job_id,root,state,assets,executor,scheduler,identity))
    return outputs

def build_one(runner,job_id,root,state,assets,executor,scheduler,identity):
    """Test and compile only the engine service, retaining attested dependency/output hashes."""
    declaration=root/ROOT/identity/"component.json"
    binary_name=REGISTRY[identity]["binary"];service_source=REGISTRY[identity]["inputs"][0]
    if not declaration.exists():return []
    value=descriptor(declaration);application=root/"v3";inputs=closure(application,identity)
    recipe_version="v1"if identity in {"boot-supervisor","background-dispatch"}or(identity==ID and value["interface_version"]==1)else"v2"
    recipe=runner.executor.compiler_recipe()+":engine-"+("context"if identity==ID else identity)+"-"+recipe_version+":release:locked:offline:debug0:key-v2"
    keyed=reuse_inputs(application,inputs)
    key=hashlib.sha256(json.dumps({"inputs":keyed,"recipe":recipe,"build":value["build"]},sort_keys=True).encode()).hexdigest()
    with runner.plugin_build_lock(key):
        artifact=assets/"artifacts"/key;binary=artifact/binary_name;receipt=artifact/"engine-receipt.json"
        reused=False
        if receipt.exists():
            if receipt.is_symlink()or binary.is_symlink()or not binary.is_file():raise ValueError("Engine artifact identity")
            saved=json.loads(receipt.read_bytes())
            if saved.get("input_key")!=key or saved.get("recipe")!=recipe or saved.get("artifact_sha256")!=hashlib.sha256(binary.read_bytes()).hexdigest():raise ValueError("Engine artifact changed")
            if any(name not in inputs or inputs[name]!=sha for name,sha in saved.get("compiled_inputs",{}).items())or not saved.get("compiled_inputs"):raise ValueError("Engine dependency attestation changed")
            reused=True
        elif (previous:=precise_previous(assets,recipe,keyed,inputs))is not None:
            # Same compiler, recipe and component manifests, and every file the earlier build's compiler
            # read is unchanged: only Rust files it never read differ (for example a module's host/ files,
            # which the root package compiles), so the earlier artifact is this build's output.
            saved,earlier=previous
            artifact.mkdir(parents=True,exist_ok=True);shutil.copyfile(earlier,binary);binary.chmod(0o555)
            if hashlib.sha256(binary.read_bytes()).hexdigest()!=saved["artifact_sha256"]:raise ValueError("Engine artifact changed during reuse")
            scheduler.Scheduler.write_record(receipt,{"input_key":key,"recipe":recipe,"compiled_inputs":saved["compiled_inputs"],"release_inputs":saved.get("release_inputs"),"inputs":inputs,"reuse_inputs":keyed,"reused_from":saved["input_key"],"reuse_rule":"compiled_inputs","artifact_sha256":saved["artifact_sha256"]})
            reused=True
        else:
            active=getattr(runner.job_context,"job",None)
            if active is None or active["job_id"]!=job_id:raise ValueError("Owned engine compilation required")
            cache=state/"engine-component-builds"/key;cache.mkdir(parents=True,exist_ok=True)
            source=cache/"source"
            if source.exists():shutil.rmtree(source)
            source.mkdir()
            # Cargo metadata needs every declared workspace member; only the
            # registered package and its dependency closure compile or key reuse.
            for name in ("Cargo.toml","Cargo.lock","build.rs","src","crates","config","abilities","plugins"):
                path=application/name
                if path.is_symlink():raise ValueError("Compiler source symlink")
                if path.is_dir():shutil.copytree(path,source/name)
                elif path.is_file():shutil.copyfile(path,source/name)
            reused_from=seed_cache(cache,assets,state,keyed,recipe,executor)
            cargo=cache/"cargo";cargo.mkdir(exist_ok=True)
            runner.executor.dependencies(active,source,cache,prepare=True)
            def phase(name,argv,network=False):
                """Run a fixed component recipe through measured protected phase admission."""
                return runner.executor.phase(active,name,"dependency"if name=="engine_metadata"else"plugin",source,cache,argv,"plugin:rust1.90:engine-"+("context"if identity==ID else identity),600,network=network)
            phase("engine_metadata",["sh","-c","cargo metadata --locked --offline --format-version 1 --no-deps > /output/component-metadata.json"])
            metadata=executor.Executor.metadata_receipt(cache/"component-metadata.json")
            local={Path(p["manifest_path"]).parent.as_posix().removeprefix("/build/"):p for p in metadata["packages"]}
            if service_source not in local or local[service_source]["name"]!=binary_name:raise ValueError("Cargo metadata disagrees with engine declaration")
            packages=[local[name]["name"]for name in local if any(path.startswith(name+"/")for path in inputs)]
            settings=settings_previous(application,assets,recipe,keyed,inputs)
            if settings is not None:packages=[local[name]["name"]for name in settings[2]]
            phase("plugin_compile",["cargo","test","--locked","--offline",*[arg for package in sorted(packages)for arg in ("-p",package)]])
            if settings is None:phase("plugin_compile",["cargo","build","--release","--locked","--offline","-p",binary_name])
            if closure(application,identity)!=inputs or closure(source,identity)!=inputs:raise ValueError("Engine source changed during build")
            def read_by(units=None):
                found={}
                for name in executor.Executor.compiler_dependencies(cache/"target",units):
                    relative=executor.Executor.local_dependency(name)
                    if relative is None:continue
                    relative=relative.removeprefix("v3/")
                    if relative.startswith("target/"):continue
                    if relative not in inputs:raise ValueError("Engine compiled undeclared input")
                    found[relative]=inputs[relative]
                return found
            if settings is None:
                compiled=read_by();shipped=sorted(read_by(set((cache/"target/release/deps").glob("*.d"))))
            else:  # the same sources, so the same files were read
                compiled={name:inputs[name]for name in settings[0]["compiled_inputs"]};shipped=settings[0]["release_inputs"]
            if not any(name.startswith(service_source+"/")for name in compiled):raise ValueError("Engine compiler attestation missing")
            output=cache/"target/release"/binary_name if settings is None else settings[1]
            if output.is_symlink()or not output.is_file()or output.stat().st_size>32*1024*1024:raise ValueError("Engine artifact bound")
            artifact.mkdir(parents=True,exist_ok=True);shutil.copyfile(output,binary);binary.chmod(0o555)
            if settings is not None and hashlib.sha256(binary.read_bytes()).hexdigest()!=settings[0]["artifact_sha256"]:raise ValueError("Earlier engine artifact changed while it was reused")
            scheduler.Scheduler.write_record(receipt,{"input_key":key,"recipe":recipe,"compiled_inputs":compiled,"release_inputs":shipped,**({"tested_packages":sorted(packages),"reuse_rule":"settings_only"}if settings else{}),"inputs":inputs,"reuse_inputs":keyed,"cargo_cache_hashes":{name:executor.Executor.artifact_hashes(cache/name)for name in ("cargo","target")},"reused_from":reused_from,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest()})
    return [{"package":identity,"build_key":key,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"reused":reused}]

def seal(root,outputs,assets):
    """Materialize the verified artifact inside the immutable generation, never live source."""
    for output in outputs:
        folder=root/ROOT/output["package"];path=folder/"component.json";value=descriptor(path)
        binary_name=REGISTRY[output["package"]]["binary"]
        binary=assets/"artifacts"/output["build_key"]/binary_name
        if hashlib.sha256(binary.read_bytes()).hexdigest()!=output["artifact_sha256"]:raise ValueError("Engine artifact changed before publication")
        target=folder/"artifact"/binary_name;target.parent.mkdir(exist_ok=True)
        if target.exists()and hashlib.sha256(target.read_bytes()).hexdigest()!=output["artifact_sha256"]:raise ValueError("Sealed engine artifact changed")
        if not target.exists():shutil.copyfile(binary,target);target.chmod(0o555)
        if "artifact_sha256"in value:
            if value["artifact_sha256"]!=output["artifact_sha256"]:raise ValueError("Sealed engine descriptor changed")
            continue
        value["artifact_sha256"]=output["artifact_sha256"]
        path.write_text(json.dumps(value,sort_keys=True,indent=2)+"\n");path.chmod(0o444)

def seal_catalog(root,job_id,assets,base_release_id=None):
    """Bind executable membership and withdrawals to the protected prior active generation."""
    import uuid
    uuid.UUID(job_id);folder=root/ROOT;folder.mkdir(parents=True,exist_ok=True)
    if base_release_id is not None:uuid.UUID(base_release_id)
    base=assets/"releases"/base_release_id if base_release_id is not None else assets/"current"
    previous=base/ROOT/"catalog.json";prior_ids=set();withdrawn=set()
    if previous.exists():
        if previous.is_symlink()or previous.stat().st_size>65536:raise ValueError("Prior engine catalog identity")
        prior=json.loads(previous.read_bytes())
        if prior.get("schema_version")!=1:raise ValueError("Prior engine catalog schema")
        prior_ids={item["id"]for item in prior["components"]};withdrawn=set(prior["withdrawn"])
    else:
        for path in (base/ROOT).glob("*/component.json"):
            prior_ids.add(descriptor(path)["id"])
    components=[]
    for path in sorted(folder.glob("*/component.json")):
        value=descriptor(path);binary=path.parent/value["executable"]
        if binary.is_symlink()or not binary.is_file()or hashlib.sha256(binary.read_bytes()).hexdigest()!=value.get("artifact_sha256"):raise ValueError("Unsealed engine membership")
        components.append({"id":value["id"],"descriptor_sha256":hashlib.sha256(path.read_bytes()).hexdigest(),"artifact_sha256":value["artifact_sha256"]})
    active={item["id"]for item in components}
    payload={"schema_version":1,"revision":job_id,"components":sorted(components,key=lambda item:item["id"]),"withdrawn":sorted((withdrawn|prior_ids)-active)}
    path=folder/"catalog.json";encoded=json.dumps(payload,sort_keys=True,indent=2)+"\n"
    if path.exists()and path.read_text()==encoded:return payload
    if path.is_symlink():raise ValueError("Engine membership symlink")
    path.write_text(encoded);path.chmod(0o444)
    return payload

def component_manifests(values):
    """The manifest part of a reuse key: every crate Cargo.toml and the component's Cargo.toml/Cargo.lock digests."""
    return {name:sha for name,sha in values.items()if name.endswith("Cargo.toml")or name.startswith(("Cargo.toml#","Cargo.lock"))}

def precise_previous(assets,recipe,keyed,inputs,limit=16):
    """An earlier artifact of the same recipe this build may reuse, as (receipt, executable path), or None.

    Rules (any doubt means None, and the component compiles as before):
    - same recipe (compiler image, flags, component and recipe version) and equal component manifests
      (every crate Cargo.toml, Cargo.toml#component, Cargo.lock#component);
    - every file in the earlier build's compiled_inputs (Cargo dep-info of its test and release compiles:
      sources, include_str!/include_bytes! targets) has the same digest now;
    - every other input that differs (changed, added or removed) is a Rust source the compiler never read,
      or the raw root Cargo.toml/Cargo.lock whose component digests are equal. A newly compiled file needs
      a mod/include line in a file that was read, so it shows up as a compiled input change. Non-Rust files
      (fixtures, embedded config) that were not read still force a build: a test may read them at run time.
    Components have no build scripts (closure() rejects them) and env! values come from the fixed recipe."""
    wanted=component_manifests(keyed);checked=0
    for receipt in sorted((assets/"artifacts").glob("*/engine-receipt.json"),key=lambda path:path.stat().st_mtime,reverse=True):
        if receipt.is_symlink():continue
        try:saved=json.loads(receipt.read_bytes())
        except (OSError,ValueError):continue
        if saved.get("recipe")!=recipe:continue
        checked+=1
        if checked>limit:return None
        compiled=saved.get("compiled_inputs")or{};earlier=saved.get("inputs")or{}
        if not compiled or not re.fullmatch(r"[a-f0-9]{64}",str(saved.get("artifact_sha256"))):continue
        if component_manifests(saved.get("reuse_inputs")or{})!=wanted:continue
        if any(inputs.get(name)!=sha for name,sha in compiled.items()):continue
        differing=[name for name in set(earlier)|set(inputs)if earlier.get(name)!=inputs.get(name)]
        if any(name not in ("Cargo.toml","Cargo.lock")and not name.endswith(".rs")for name in differing):continue
        executable=[path for path in receipt.parent.iterdir()if path.name!="engine-receipt.json"]
        if len(executable)!=1 or executable[0].is_symlink()or not executable[0].is_file():continue
        if hashlib.sha256(executable[0].read_bytes()).hexdigest()!=saved["artifact_sha256"]:continue
        return saved,executable[0]
    return None

TEST_MODULE=re.compile(r"#\[cfg\(test\)\]\s*mod\s+\w+\s*\{")
FOLDER_LISTING=re.compile(r"read_dir\(|walkdir|WalkDir|\bglob\(")

def settings_crates(root,inputs,changed):
    """The crate folders whose tests can read these config/ files, or None when shipped code names one in an embed.

    A crate counts when its source mentions the file's name in any way (a const, a join) or lists folders of the
    source tree. When it names the file outside a test module, its users count too: their tests may run that code."""
    found=set();named=set();users={}
    crates=[(root/name).parent for name in inputs if name.startswith("crates/")and name.endswith("/Cargo.toml")]
    for crate in crates:
        parsed=tomllib.loads((crate/"Cargo.toml").read_text())
        tables=[parsed,*parsed.get("target",{}).values()]
        for dependency in(d for t in tables for k in("dependencies","dev-dependencies","build-dependencies")for d in t.get(k,{}).values()):
            if isinstance(dependency,dict)and"path"in dependency:users.setdefault((crate/dependency["path"]).resolve(),set()).add(crate.resolve())
    for name in inputs:
        if not name.endswith(".rs"):continue
        source=root/name;crate=source.parent
        while not (crate/"Cargo.toml").is_file():crate=crate.parent
        # Comments blanked at their length, so positions stay.
        text=re.sub(r"(?m)^[ \t]*//.*$",lambda line:" "*len(line[0]),source.read_text(errors="replace"))
        whole=source.name=="tests.rs"or source.parent==crate/"tests";module=TEST_MODULE.search(text)
        end=text.find("\n}",module.start())if module else -1
        tests=range(len(text)+1)if whole else range(module.start(),end if end>=0 else len(text))if module else range(0)
        for site in EMBED.finditer(text):
            target=((source.parent/site[1])if site[1]else(crate/site[2].lstrip("/"))).resolve()
            if site.start()not in tests and any((root/c).resolve()==target for c in changed):return None
        sites=[(c,m.start())for c in changed for m in re.finditer(r"(?<![\w.-])"+re.escape(c.rsplit("/",1)[1])+r"(?![\w.-])",text)]
        named.update(c for c,_ in sites)
        if "CARGO_MANIFEST_DIR"in text and re.search(r'"config"|config/',text)and FOLDER_LISTING.search(text):found.add(crate.relative_to(root).as_posix())
        if not sites:continue
        reached={crate.resolve()};queue=list(reached)if any(at not in tests for _,at in sites)else[]
        while queue:
            for user in users.get(queue.pop(),()):
                if user not in reached:reached.add(user);queue.append(user)
        found|={c.relative_to(root.resolve()).as_posix()for c in reached}
    return sorted(found)if named==changed else None

def settings_previous(root,assets,recipe,keyed,inputs,limit=16):
    """An earlier artifact whose inputs differ from these only in config/ files its release compile never read, as
    (receipt, executable path, crates whose tests name those files), or None (#735: one number in a settings file ran
    every crate's tests and a release build, past the 600 s limit). Any doubt means None: everything is built and tested."""
    wanted=component_manifests(keyed)
    receipts=sorted((assets/"artifacts").glob("*/engine-receipt.json"),key=lambda path:path.stat().st_mtime,reverse=True)
    for receipt in receipts[:limit*len(REGISTRY)]:
        if receipt.is_symlink():continue
        try:saved=json.loads(receipt.read_bytes())
        except (OSError,ValueError):continue
        if saved.get("recipe")!=recipe or not saved.get("release_inputs")or not saved.get("compiled_inputs"):continue
        if component_manifests(saved.get("reuse_inputs")or{})!=wanted:continue
        earlier=saved.get("inputs")or{}
        changed={name for name in set(earlier)|set(inputs)if earlier.get(name)!=inputs.get(name)}-{"Cargo.toml","Cargo.lock"}
        if not changed or any(not name.startswith("config/")or name not in earlier or name not in inputs or name in saved["release_inputs"]for name in changed):continue
        crates=settings_crates(root,inputs,changed)
        executable=[path for path in receipt.parent.iterdir()if path.name!="engine-receipt.json"]
        if not crates or len(executable)!=1 or executable[0].is_symlink()or not executable[0].is_file():continue
        if hashlib.sha256(executable[0].read_bytes()).hexdigest()!=saved.get("artifact_sha256"):continue
        return saved,executable[0],crates
    return None

def selectable_receipts(assets):
    """Receipts whose engine-component-builds folder seed_cache may still copy from; the broker prunes the rest."""
    return sorted((assets/"artifacts").glob("*/engine-receipt.json"),key=lambda path:path.stat().st_mtime,reverse=True)[:32]

def seed_cache(cache,assets,state,inputs,recipe,executor):
    """Reuse only integrity-checked Cargo caches from the same locked manifests and pinned recipe."""
    for receipt in selectable_receipts(assets):
        if receipt.is_symlink():raise ValueError("Engine cache receipt symlink")
        previous=json.loads(receipt.read_bytes());key=previous.get("input_key","")
        if not re.fullmatch(r"[a-f0-9]{64}",key)or previous.get("recipe")!=recipe:continue
        old_inputs=previous.get("reuse_inputs",{})
        def manifests(values):return {name:sha for name,sha in values.items()if name.endswith("Cargo.toml")or name.startswith(("Cargo.toml#","Cargo.lock"))}
        if not old_inputs or manifests(inputs)!=manifests(old_inputs):continue
        source=state/"engine-component-builds"/key
        recorded=previous.get("cargo_cache_hashes")
        if not recorded or source==cache or not all((source/name).is_dir()for name in ("cargo","target")):continue
        actual={name:executor.Executor.artifact_hashes(source/name)for name in ("cargo","target")}
        if actual!=recorded:raise ValueError("Retained engine Cargo cache changed")
        for name in ("cargo","target"):
            if (cache/name).exists():shutil.rmtree(cache/name)
            shutil.copytree(source/name,cache/name)
        if actual!={name:executor.Executor.artifact_hashes(source/name)for name in ("cargo","target")}or actual!={name:executor.Executor.artifact_hashes(cache/name)for name in ("cargo","target")}:
            raise ValueError("Engine Cargo cache changed during reuse")
        return key
    return None
