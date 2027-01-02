"""Installation-owned paths and identities, never model arguments."""
import json,math,os,pwd,re,stat,sys
from pathlib import Path
# Reviewed scheduler defaults merged with protected installation JSON. Config: build-service/scheduler-defaults.json -> mode, orphan_after_seconds and resource thresholds.
MEMORY_KEYS={"compiler_memory_default_bytes","compiler_memory_min_bytes","compiler_memory_max_bytes","allow_live_memory_increase"}
# Protected compiler ceilings and live growth. Config: build-service/scheduler-defaults.json -> compiler_memory_default_bytes, compiler_memory_min_bytes, compiler_memory_max_bytes, allow_live_memory_increase; installation JSON overrides.
def memory_policy(policy):
 """Select the protected compiler policy; existing job ceilings remain pinned."""
 return {k:policy.get(k,{"compiler_memory_default_bytes":12*1024**3,"compiler_memory_min_bytes":1024**3,"compiler_memory_max_bytes":16*1024**3,"allow_live_memory_increase":False}[k])for k in sorted(MEMORY_KEYS)}
def memory_policy_digest(policy):
 """Bind broker/helper adoption to the same root-owned policy revision."""
 import hashlib
 return hashlib.sha256(json.dumps(memory_policy(policy),sort_keys=True,separators=(",",":")).encode()).hexdigest()
CPU_KEYS={"cpu_budget_millis","cpu_priority"}
# Build tuning (see build-service/README.md "Tuning settings"); when each is taken over: how_applied.
TUNING_KEYS={"cargo_build_jobs","test_threads","filtered_test_threads","suite_side_threads","ui_test_concurrency","release_cpu_shares","early_confined_jobs","cpu_floor_millis","cpu_phase_weights","phase_pids_limit"}
def validate_tuning(policy):
 """Bound build parallelism and CPU sharing; values outside these ranges are refused."""
 cores=os.cpu_count()or 1
 for key,low,high in [("cargo_build_jobs",1,64),("test_threads",1,64),("filtered_test_threads",1,64),("suite_side_threads",0,64),("ui_test_concurrency",1,8),("release_cpu_shares",2,1024),("early_confined_jobs",1,64),("phase_pids_limit",256,16384)]:
  if type(policy.get(key))is not int or not low<=policy[key]<=high:raise ValueError("Invalid build tuning: "+key)
 floors=policy.get("cpu_floor_millis")
 if not isinstance(floors,dict)or "default"not in floors or any(not isinstance(k,str)or type(v)is not int or not 100<=v<=cores*1000 for k,v in floors.items()):raise ValueError("Invalid build tuning: cpu_floor_millis")
 weights=policy.get("cpu_phase_weights")
 if not isinstance(weights,dict)or any(not isinstance(k,str)or type(v)is not int or not 1<=v<=10 for k,v in weights.items()):raise ValueError("Invalid build tuning: cpu_phase_weights")
RESOURCE_KEYS=MEMORY_KEYS|CPU_KEYS
# The automatic check of an uncertain release holding the queue (host.py Broker.uncertain_watch; README
# "Uncertain release check"). Config: build-service/scheduler-defaults.json -> uncertain_auto_resolve,
# uncertain_alert_minutes, uncertain_alert_repeat_minutes; installation JSON overrides, read live.
UNCERTAIN_KEYS={"uncertain_auto_resolve","uncertain_alert_minutes","uncertain_alert_repeat_minutes"}
UNCERTAIN_MODES=("off","observe","on","on_conflict_adopt")
def uncertain_policy(policy):
 """mode ("off" only alerts, "observe" records what it would do, "on" also acts, "on_conflict_adopt" also adopts a
 served, healthy release whose only obstacle is a checkout promotion conflict as the queue base) and alert timing in seconds."""
 mode=policy.get("uncertain_auto_resolve","observe");first=policy.get("uncertain_alert_minutes",5);repeat=policy.get("uncertain_alert_repeat_minutes",30)
 if mode not in UNCERTAIN_MODES:raise ValueError("Invalid uncertain_auto_resolve: off, observe, on or on_conflict_adopt")
 if type(first)is not int or not 1<=first<=1440 or type(repeat)is not int or not 5<=repeat<=1440:raise ValueError("Invalid uncertain alert minutes")
 return {"mode":mode,"alert_seconds":first*60,"repeat_seconds":repeat*60}
def page_tests(policy):
 """(page tests at once, free bytes a further one must leave for a compile). README "Release priority"."""
 most=(policy or{}).get("page_tests_max",1);room=(policy or{}).get("page_tests_free_bytes",10*1024**3)
 lanes=(policy or{}).get("page_test_lanes",1)
 if type(lanes)is not int or not 1<=lanes<=4 or type((policy or{}).get("page_tests_follow_live",True))is not bool:
  raise ValueError("Invalid scheduler policy: page_test_lanes is 1-4, page_tests_follow_live true or false")
 if type(most)is not int or not 1<=most<=4 or type(room)is not int or not 4*1024**3<=room<=64*1024**3:
  raise ValueError("Invalid scheduler policy: page_tests_max is 1-4, page_tests_free_bytes 4-64 GiB")
 return most,room
def idle_sleep(policy):
 """(minutes without work or requests before the broker sleeps, 0 = never; longest sleep in minutes). README "Sleep when idle"."""
 after=(policy or{}).get("idle_sleep_minutes",0);longest=(policy or{}).get("idle_wake_minutes",60)
 if type(after)is not int or not(after==0 or 5<=after<=1440)or type(longest)is not int or not 15<=longest<=1440:
  raise ValueError("Invalid scheduler policy: idle_sleep_minutes is 0 or 5-1440, idle_wake_minutes 15-1440")
 return after,longest
# Read live at each decision (host.py Broker._merge_policy, Broker._uncertain_policy), so a live edit never needs a broker restart.
LIVE_KEYS={"check_merge_max_members","merge_queued_releases","merge_max_members","merge_precheck","merge_light_max_members","merge_unchecked_max_members","merge_precheck_here","merge_same_files","merge_shared_build_files","merge_wait_seconds","early_release_work","early_release_wait_seconds","idle_sleep_minutes","idle_wake_minutes"}|UNCERTAIN_KEYS
# The release in the compile slot comes first (build-service/README.md "Release priority"). Three ranks in
# Resources.rebalance_cpu while any release runs: a Rust release's phases weigh `weight`, other releases' phases
# (UI, plugin, host) `other_release_weight`, checks their plain weight without the age bonus and at least
# `check_floor_millis`; check containers start with `check_shares` CPU shares; with `preempt_checks` a release step
# that waits for memory headroom stops running checks (youngest first) and queues them again behind it. Read live
# at each decision (host.py Broker._release_priority); a capped compiler phase is admitted at its measured peak plus
# `compiler_margin_percent` (0: at its cap). PRIORITY_OFF is the behaviour before it.
PRIORITY_KEYS={"release_priority","page_tests_max","page_tests_free_bytes"}
LIVE_KEYS|=PRIORITY_KEYS
PRIORITY_BOUNDS={"weight":(1,32),"other_release_weight":(1,32),"check_shares":(2,1024),"check_floor_millis":(100,4000),
                 "compiler_margin_percent":(0,100)}
PRIORITY_OFF={"weight":1,"other_release_weight":1,"check_shares":1024,"check_floor_millis":100,"preempt_checks":False,
              "compiler_margin_percent":0}
def release_priority(policy):
 """The validated scheduler.release_priority values; a missing key reads as off."""
 value=(policy or{}).get("release_priority")
 if value is None:return dict(PRIORITY_OFF)
 value=without_newer("release_priority",value)
 if(not isinstance(value,dict)or set(value)!=set(PRIORITY_BOUNDS)|{"preempt_checks"}or type(value["preempt_checks"])is not bool
    or any(type(value[k])is not int or not low<=value[k]<=high for k,(low,high)in PRIORITY_BOUNDS.items())):raise ValueError("Invalid scheduler policy: release_priority")
 return dict(value)
# The name servers every app container starts with (README "App name servers"). Without them Docker copies the host's own
# at that moment: after a Wi-Fi drop that was the home router, which the app's firewall blocks (#994).
def app_name_servers(policy):
 """scheduler.app_name_servers: 2 or 3 different public IPv4 addresses. A private one is unreachable from the app."""
 import ipaddress
 value=policy.get("app_name_servers",scheduler_defaults()["app_name_servers"])
 try:public=isinstance(value,list)and all(isinstance(a,str)and ipaddress.IPv4Address(a).is_global for a in value)
 except ValueError:public=False
 if not public or not 2<=len(set(value))==len(value)<=3:raise ValueError("Invalid scheduler policy: app_name_servers is 2 or 3 different public IPv4 addresses")
 return list(value)
# Processor weight, optional processor cap, memory and task limit of each app container, and the
# build jobs' processor weight (docs/capacity.md). Config: build-service/scheduler-defaults.json ->
# container_capacity; the installed build-service.json may override any key of any role.
CAPACITY_ROLES=("api","loop","browser","worker")
# The least memory each role starts with; caps start at one processor.
CAPACITY_MEMORY_FLOOR={"api":512*1024**2,"loop":1024**3,"browser":1024**3,"worker":512*1024**2}
def host_memory_bytes():
 """MemTotal of this host; a generous bound when /proc is unreadable."""
 try:
  for line in Path("/proc/meminfo").read_text().splitlines():
   if line.startswith("MemTotal:"):return int(line.split()[1])*1024
 except (OSError,ValueError,IndexError):pass
 return 1024**4
def container_capacity(policy):
 """Each app role's settings, merged key by key over the reviewed defaults, plus `builds`.
 Refuses unknown roles or keys and values outside their ranges."""
 defaults=scheduler_defaults()["container_capacity"]
 given=without_newer("container_capacity",policy.get("container_capacity",{}))
 if isinstance(given,dict):given={role:without_newer("container_capacity."+role,x)for role,x in given.items()}
 if not isinstance(given,dict)or set(given)-{*CAPACITY_ROLES,"builds"}or any(not isinstance(v,dict)for v in given.values()):raise ValueError("Invalid container capacity")
 cores=os.cpu_count()or 1;memory=host_memory_bytes();result={}
 for role in CAPACITY_ROLES:
  value={**defaults[role],**given.get(role,{})}
  # A reviewed default larger than a small host shrinks to its memory; an operator value is checked.
  if "memory_bytes"not in given.get(role,{})and type(value["memory_bytes"])is int:value["memory_bytes"]=min(value["memory_bytes"],max(memory,CAPACITY_MEMORY_FLOOR[role]))
  if set(value)!={"cpu_weight","cpu_cap","memory_bytes","pids_limit"}:raise ValueError("Invalid container capacity: "+role)
  if type(value["cpu_weight"])is not int or not 1<=value["cpu_weight"]<=10000:raise ValueError("Invalid container capacity: "+role+".cpu_weight")
  cap=value["cpu_cap"]
  if cap is not None and(type(cap)not in (int,float)or not 1<=cap<=cores):raise ValueError("Invalid container capacity: "+role+".cpu_cap")
  if type(value["memory_bytes"])is not int or not CAPACITY_MEMORY_FLOOR[role]<=value["memory_bytes"]<=memory:raise ValueError("Invalid container capacity: "+role+".memory_bytes")
  pids=value["pids_limit"]
  if pids is not None and(type(pids)is not int or not 256<=pids<=65536):raise ValueError("Invalid container capacity: "+role+".pids_limit")
  result[role]=value
 builds={**defaults["builds"],**given.get("builds",{})}
 # "idle" (the default) is systemd's CPUWeight=idle: builds take only processor time the app leaves.
 if set(builds)!={"cpu_weight","io_weight"}or builds["cpu_weight"]!="idle"and(type(builds["cpu_weight"])is not int or not 1<=builds["cpu_weight"]<=10000):raise ValueError("Invalid container capacity: builds")
 # io_weight: build slices' disk weight (systemd IOWeight, enforced through iocost); null leaves disk sharing untouched.
 if builds["io_weight"]is not None and(type(builds["io_weight"])is not int or not 1<=builds["io_weight"]<=10000):raise ValueError("Invalid container capacity: builds")
 result["builds"]=builds
 return result
def runc_cpu_weight(shares):
 """The cgroup cpu.weight runc 1.3 and later gives Docker CPU shares (1024 shares = weight 100)."""
 if shares<=2:return 1
 if shares>=262144:return 10000
 level=math.log2(shares)
 return math.ceil(10**((level*level+125*level)/612-7/34))
def cpu_shares(weight):
 """The fewest Docker CPU shares that runc turns into at least cgroup weight `weight` (1-10000)."""
 low,high=2,262144
 while low<high:
  middle=(low+high)//2
  if runc_cpu_weight(middle)>=weight:high=middle
  else:low=middle+1
 return low
def cpu_policy(policy):
 return {"cpu_budget_millis":policy.get("cpu_budget_millis",0),"cpu_priority":policy.get("cpu_priority","balanced")}
def resource_policy(policy):
 return {**memory_policy(policy),**cpu_policy(policy)}
def resource_policy_digest(policy):
 import hashlib
 return hashlib.sha256(json.dumps(resource_policy(policy),sort_keys=True,separators=(",",":")).encode()).hexdigest()
# Allowed range of each broker steward detector threshold. Config: build-service/scheduler-defaults.json -> steward.
STEWARD_LIMITS={"wait_other_seconds":(30,86400),"queued_idle_seconds":(30,86400),"revoked_not_terminal_seconds":(0,86400),
 "needs_input_seconds":(60,86400),"approval_waiting_seconds":(60,86400),"install_refused_seconds":(0,86400),
 "timer_missed_periods":(1,10),"timer_default_period_seconds":(60,7*86400),"provider_error_seconds":(0,86400),
 "check_dropped_seconds":(0,86400),"reopen_window_seconds":(0,7*86400),"max_runs":(0,4),"retry_seconds":(60,86400)}
# When a build audit starts (README "When the audit runs"); an installation may override single keys. Config:
# build-service/scheduler-defaults.json -> audit_timing.
AUDIT_TIMING_MODES=("auto","early","late")
AUDIT_TIMING_LIMITS={"busy_waiting_jobs":(1,100),"busy_wait_minutes":(1,1440),"calm_minutes":(0,1440),"auditor_restarts":(0,20)}
AUDIT_TIMING_SWITCHES=frozenset({"audit_checks","stop_on_send_back"})
# Fast releases (README "Fast releases"). Config: build-service/scheduler-defaults.json -> fast_lane.
FAST_LANE_MODES=("off","auto","always")
FAST_LANE_SWITCHES=frozenset({"audit_first","route_additions","full_ahead"})
FAST_LANE_LIMITS={"gate_seconds":(0,3600)}
# The queue place a failed release keeps for its fix (README "A failed release keeps its place") and the most one build's
# owner may set for it (README "Settings for one build"). Config: build-service/scheduler-defaults.json.
FAILED_HOLD_LIMITS={"hold_minutes":(0,480),"audit_hold_minutes":(0,480),"reminder_minutes":(0,480),"tries":(0,20)}
# How many build lessons one reply shows, and their size together (README "Build lessons").
LESSON_HINT_LIMITS={"edit":(0,60),"failure":(0,60),"reply_bytes":(500,20000)}
# When the broker retires a build lesson by itself (docs/build-lessons.md "Pruning").
LESSON_PRUNING_LIMITS={"min_answers":(3,200),"not_needed_percent":(50,100),"wrong_sessions":(1,20)}
BUILD_SETTINGS_LIMITS={"more_minutes":(0,120),"extra_tries":(0,10),"check_minutes":(0,180),"page_test_minutes":(0,120),
 "page_test_file_seconds":(0,1800),"step_minutes":(0,240),"quiet_seconds":(0,1800),"more_time_percent":(0,100),"more_time_times":(0,5),"audit_tries":(0,20)}
# How long runs may take, for everyone (README "Time limits"); one build's own value replaces it (time_limit).
TIME_LIMITS={"page_test_minutes":(5,120),"page_test_file_seconds":(60,1800),"step_minutes":(10,240),"quiet_seconds":(30,1800),"more_time_times":(1,5)}
def time_limit(scheduler,job,name):
 """One time limit as it holds for this job: what its session set for its own build, else everyone's setting now."""
 own=((job or{}).get("build_settings")or{}).get(name)
 if own:return own
 group="check_reactions"if name=="more_time_percent"else"time_limits"
 return{**scheduler_defaults()[group],**((scheduler or{}).get(group)or{})}[name]
BUILD_SETTINGS_SWITCHES=frozenset({"early_audit","build_alone"})
# Allowed range of each install safety setting (trial_ui_fixture is a web/ or ui/ fixture path). Config: build-service/scheduler-defaults.json -> install_safety.
INSTALL_SAFETY_LIMITS={"trial_ui_fixture":(0,0),"trial_timeout_seconds":(60,3600),"rollback_window_seconds":(600,7*86400),
 "rollback_min_tasks":(2,10),"unreleased_limit_seconds":(1800,7*86400),"decision_hold_seconds":(0,3600),
 "front_check_timeout_seconds":(60,7200)}
def scheduler_defaults():
 """Load reviewed source defaults; protected installation overrides remain the operator authority."""
 path=Path(__file__).with_name("scheduler-defaults.json")
 if path.is_symlink():raise PermissionError("Scheduler defaults symlink")
 return json.loads(path.read_text())
# Keys still accepted so installed configs load, but nothing reads them (cleanup audit 12-20). failure_grace_seconds
# in particular is not what keeps a failed release's claims: park_after_minutes (15 min) is. A broker install
# leaves them out of the config it writes (lifecycle.install), so the next broker can stop accepting them.
# worker_control stays a default and required path until the checkout's config.py no longer requires it (the
# release login runs the checkout's buildctl): dropping it in the same release broke every operator call 12-20.
IGNORED_KEYS=("gate_container","code_index_ledger_max_bytes")
IGNORED_SCHEDULER_KEYS=("failure_grace_seconds","note_ttl_seconds","orphan_release_seconds","documentation_review_order",
    "post_deployment_indexing","docs_daily")
def ignored_keys(value):
 """The accepted but unread keys an installation config sets, as dotted names, for a startup warning (no removal)."""
 scheduler=value.get("scheduler")if isinstance(value,dict)and isinstance(value.get("scheduler"),dict)else{}
 return [k for k in IGNORED_KEYS if isinstance(value,dict)and k in value]+["scheduler."+k for k in IGNORED_SCHEDULER_KEYS if k in scheduler]
# Computed by validate() from the service and source accounts, never read from the file.
DERIVED_KEYS=("service_uid","service_gid","service_home","source_uid")
# Every scheduler key this release reads (validate refuses others unless told they come from a newer release).
SCHEDULER_KEYS=frozenset({"app_name_servers","time_limits","lesson_hints","lesson_pruning","page_test_lanes","page_tests_follow_live","failed_release_hold","build_settings_max","check_merge_max_members","filtered_tests_on_sidekick","check_reactions","filtered_test_threads","queue_pause_minutes","audit_timing","fast_lane","candidate_tasks","page_tests_max","page_tests_free_bytes","idle_sleep_minutes","idle_wake_minutes","docs_daily","cancelled_draft_keep_seconds","page_release_keep_seconds","install_release_grace_seconds","install_turn_seconds","retention_days","early_confined","package_cache_auto_refresh","package_cache_refresh_after_seconds","package_cache_refresh_retry_seconds","mode","orphan_after_seconds","reserve_bytes","reserve_percent","max_phases","max_parked","memory_pressure_percent","ui_file_reservations","max_ui_preparations","max_rust_checks","component_indexing","concurrent_ui_preparation","ui_test_image","package_ram_bytes","package_tmpfs_bytes","task_aware_cleanup","disk_min_free_bytes","disk_grace_seconds","disk_cleanup_batch","disk_image_max_age_seconds","rollback_keep_releases","rollback_keep_archives","documentation_review_order","post_deployment_indexing","package_cache_enabled","package_cache_download_workers","package_cache_max_age_seconds","package_cache_retention_seconds","package_cache_max_bytes","package_cache_prepare_memory_bytes","failure_grace_seconds","park_after_minutes","startup_ready_seconds","boot_read_seconds","closeout_grace_seconds","failed_scratch_retention_seconds","cargo_download_retention_seconds","orphan_release_seconds","note_ttl_seconds","registry_retention_seconds","registry_keep_finished","registry_high_water","housekeeping_full_seconds","slow_hold_seconds","slow_hold_report_gap_seconds","memory_pressure_headroom_factor","local_operator","operators","secret_env_names","remote_tests","sidekick","production","container_capacity","authorship_gate","worker_container","session_reconcile","board","steward","install_safety","test_skip_shadow","merge_queued_releases","merge_max_members","merge_precheck","merge_light_max_members","merge_unchecked_max_members","merge_precheck_here","merge_same_files","merge_shared_build_files","merge_wait_seconds","warm_target_in_place","warm_target_cold_rebuild_days","warm_check_targets","early_release_work","early_release_wait_seconds","checks_wait_for_sidekick","checks_sidekick_wait_minutes"})|RESOURCE_KEYS|TUNING_KEYS|UNCERTAIN_KEYS|PRIORITY_KEYS
# Unknown scheduler keys a lenient validate let through in this process (load() names them once); "GROUP.KEY" inside a group.
NEWER_KEYS_SEEN=set()
SIDEKICK_KEYS=frozenset({"enabled","host","user","key","known_hosts","pause_seconds","max_failures","trust_test_failures","release_retry_seconds","release_retry_attempts","return_probe_seconds","compile_ahead","page_tests_max","page_test_files","page_tests_wait_seconds"})
# Every key this release reads inside each group of settings. A newer release's further key is treated like a key outside
# the groups (#1024: buildctl refused every command until the release that brought fast_lane.full_ahead was committed).
GROUP_KEYS={"board":{"session_notes_per_task","automatic_notes_per_task","max_open"},"sidekick":SIDEKICK_KEYS,"remote_tests":SIDEKICK_KEYS,
 "production":{"sidekick","server_cpus","server_memory_bytes"},"steward":set(STEWARD_LIMITS),
 "audit_timing":{*AUDIT_TIMING_LIMITS,*AUDIT_TIMING_SWITCHES,"mode"},"fast_lane":{*FAST_LANE_SWITCHES,*FAST_LANE_LIMITS,"mode","always_tests"},
 "failed_release_hold":set(FAILED_HOLD_LIMITS),"time_limits":set(TIME_LIMITS),"lesson_hints":set(LESSON_HINT_LIMITS),
 "lesson_pruning":{*LESSON_PRUNING_LIMITS,"enabled"},"build_settings_max":{*BUILD_SETTINGS_LIMITS,*BUILD_SETTINGS_SWITCHES},
 "check_reactions":{"hints","reuse_passed","affected_tests","split_areas","more_time_percent"},"install_safety":set(INSTALL_SAFETY_LIMITS),
 "release_priority":{*PRIORITY_BOUNDS,"preempt_checks"},"container_capacity":{*CAPACITY_ROLES,"builds"},
 **{"container_capacity."+role:{"cpu_weight","cpu_cap","memory_bytes","pids_limit"}for role in CAPACITY_ROLES},
 "container_capacity.builds":{"cpu_weight","io_weight"}}
def settings_group(policy,path):
 """The group at "GROUP" or "GROUP.PART" of a scheduler policy, or None."""
 for part in path.split("."):policy=policy.get(part)if isinstance(policy,dict)else None
 return policy if isinstance(policy,dict)else None
def newer_group_keys(policy):
 """{"GROUP.KEY": value} for each key inside a settings group that this release does not read."""
 return {path+"."+str(k):x for path,known in GROUP_KEYS.items()for k,x in(settings_group(policy,path)or{}).items()if k not in known}
def without_newer(path,group):
 """A group without the newer release's keys a lenient validate let through: it is read, they are not."""
 return {k:x for k,x in group.items()if path+"."+str(k)not in NEWER_KEYS_SEEN}if isinstance(group,dict)else group
def validate(value,newer_keys=()):
 """Validate installation authority, topology and the bounded API process/thread budget."""
 if not isinstance(value,dict):raise ValueError("Configuration must be an object")
 # Keys validate() itself derives from the accounts are recomputed below: a config that already carries them (a
 # validated copy, or one an installer wrote back) must validate the same, or every later install refuses it (12-21).
 value={k:x for k,x in value.items() if k not in DERIVED_KEYS}
 allowed={"instance","checkout_root","service_account","source_owner","state_root","workspace_root","runtime_root","app_state_root","install_root","service_dir","app_uid","app_gid","worker_uid","worker_gid","api_container","loop_container","gate_container","bind_address","port","public_origin","worker_control","api_pids_limit","scheduler","code_index_ledger_max_bytes"}
 if set(value)-allowed:raise ValueError("Unknown installation field")
 v=dict(value)
 # install_drain_seconds (how long broker_install waits before it logs what it waits on) is checked on its own below.
 drain=v["scheduler"].get("install_drain_seconds",600)if isinstance(v.get("scheduler"),dict)else 600
 if isinstance(v.get("scheduler"),dict):v["scheduler"]={k:x for k,x in v["scheduler"].items()if k!="install_drain_seconds"}
 # Retired Code Index keys (code_index_ledger_max_bytes, post_deployment_indexing,
 # documentation_review_order) stay accepted so existing installed configs still load.
 policy=v.get("scheduler",{})
 if not isinstance(policy,dict):raise ValueError("Invalid scheduler policy")
 unknown=sorted(set(policy)-SCHEDULER_KEYS)
 # A key this release does not know was written by a newer release (its installer freezes its own defaults): a
 # caller may tolerate it (newer_keys: True for any, else the names it accepts) and it then passes through
 # unread, so a rollback or an older installer never refuses or drops it. Any other unknown key is refused.
 refused=[k for k in unknown if newer_keys is not True and k not in set(newer_keys or ())]
 inner=newer_group_keys(policy)
 refused+=[k for k in sorted(inner)if newer_keys is not True and k not in set(newer_keys or ())]
 if refused:raise ValueError("Invalid scheduler policy: unknown "+", ".join(refused)[:300])
 NEWER_KEYS_SEEN.update(unknown,inner)
 # Set aside while the groups are checked, and put back unread at the end.
 if inner:
  policy=json.loads(json.dumps(policy))
  for name in inner:
   path,key=name.rsplit(".",1);del settings_group(policy,path)[key]
 policy={**scheduler_defaults(),**policy}
 cpu=cpu_policy(policy)
 if type(cpu["cpu_budget_millis"])is not int or cpu["cpu_budget_millis"]!=0 and not 1000<=cpu["cpu_budget_millis"]<=max(1,(os.cpu_count()or 1)-1)*1000:raise ValueError("CPU budget must retain host headroom")
 if type(cpu["cpu_priority"])is not str or cpu["cpu_priority"]not in {"balanced","broker"}:raise ValueError("Invalid CPU priority")
 policy.update(cpu)
 validate_tuning(policy)
 container_capacity(policy);app_name_servers(policy)
 # Checkout paths changed outside a release without an authorship entry (stream D2): "report"
 # lists them in preflight, "enforce" refuses the release, "off" skips the check.
 if policy.get("authorship_gate","report")not in {"report","enforce","off"}:raise ValueError("Invalid authorship gate")
 # Stream D5: a session may reconcile its own uncertain release and ship checkout drift
 # (build_work reconcile / rebuild_checkout). "off" keeps both local-operator only and
 # "confirm" also demands a bounded host-authorization lease.
 if policy.get("session_reconcile","own")not in {"off","own","confirm"}:raise ValueError("Invalid session reconciliation policy")
 uncertain_policy(policy)
 # Blocker board limits (board_host.py reads them from the installed file): open notes sessions write per task,
 # the newest automatic broker notes kept per task (older ones are archived as superseded), open session notes in all.
 board=policy.get("board",{})
 if not isinstance(board,dict)or set(board)-GROUP_KEYS["board"]or any(type(x)is not int or not 1<=x<=10000 for x in board.values()):raise ValueError("Invalid board policy")
 # Stream D4: the tool worker in its own container (`<api>-worker`, a follower of the API image).
 # Off by default; on only takes effect once the host has its network and firewall (README).
 if type(policy.get("worker_container",False))is not bool:raise ValueError("Invalid worker_container switch")
 # The local operator's broker identity; switch only while no local task is open (task keys hash it).
 if policy.get("local_operator","codex-local")not in {"codex-local","t480"}:raise ValueError("Invalid local operator identity")
 # Per-key operator identities a restricted SSH key may name (operator_shell.py); the local operator is always one.
 names=policy.get("operators",[])
 if not isinstance(names,list)or len(names)>16 or any(not isinstance(n,str)or not re.fullmatch(r"[a-z0-9][a-z0-9-]{1,30}",n)for n in names):raise ValueError("Invalid operator identities")
 # Extra container environment variable names whose values build output redacts (host.secret_env_values).
 names=policy.get("secret_env_names",[])
 if not isinstance(names,list)or len(names)>64 or any(not isinstance(n,str)or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]{0,127}",n)for n in names):raise ValueError("Invalid secret environment names")
 if policy["mode"]not in {"observe","enforce"}or type(policy["orphan_after_seconds"])is not int or not 60<=policy["orphan_after_seconds"]<=86400:raise ValueError("Invalid ownership policy")
 # Seconds a broker_install waits for running jobs before it logs what it waits on (host_helper); it keeps waiting after.
 if type(drain)is not int or not 1<=drain<=86400:raise ValueError("Invalid install drain wait")
 policy["install_drain_seconds"]=drain
 # How long a built release may stay parked waiting for the build audit before it expires (host._resume_parked).
 if type(policy.get("park_after_minutes",15))is not int or not 5<=policy.get("park_after_minutes",15)<=60:raise ValueError("Invalid parked-release limit")
 # How long the supervisor waits for a starting broker to answer its socket probe (install._supervisor).
 idle_sleep(policy);page_tests(policy)
 if type(policy.get("startup_ready_seconds",90))is not int or not 10<=policy.get("startup_ready_seconds",90)<=900:raise ValueError("Invalid broker startup readiness wait")
 # How long a release repeats its boot host read when the socket does not answer (host.boot_read_seconds).
 if type(policy.get("boot_read_seconds",30))is not int or not 5<=policy.get("boot_read_seconds",30)<=300:raise ValueError("Invalid boot host read wait")
 if type(policy.get("closeout_grace_seconds",604800))is not int or not 86400<=policy.get("closeout_grace_seconds",604800)<=30*86400:raise ValueError("Invalid failed-closeout grace window")
 # How long the artifact pruner keeps the draft of a closed task whose release was cancelled, so it can be reopened (#561).
 if type(policy.get("cancelled_draft_keep_seconds",691200))is not int or not 7200<=policy.get("cancelled_draft_keep_seconds",691200)<=30*86400:raise ValueError("Invalid cancelled-draft keep time")
 # orphan_release_seconds is retired (orphans keep claims until taken over or abandoned); installed configs may still carry it.
 if type(policy.get("note_ttl_seconds",86400))is not int or not 3600<=policy.get("note_ttl_seconds",86400)<=604800:raise ValueError("Invalid blocker note lifetime")
 # Broker record retention (retention.py): 0 keeps every record; otherwise finished tasks' records older than
 # this many days are trimmed (open, failed/uncertain and pending records are always kept).
 if type(policy.get("retention_days",0))is not int or not(policy.get("retention_days",0)==0 or 7<=policy.get("retention_days",0)<=365):
  raise ValueError("Invalid scheduler policy: retention_days")
 if type(policy.get("housekeeping_full_seconds",30))is not int or not 10<=policy.get("housekeeping_full_seconds",30)<=600:
  raise ValueError("Invalid scheduler policy: housekeeping_full_seconds")
 if type(policy.get("slow_hold_seconds",2))is not int or not 1<=policy.get("slow_hold_seconds",2)<=60:
  raise ValueError("Invalid scheduler policy: slow_hold_seconds")
 if type(policy.get("slow_hold_report_gap_seconds",10))is not int or not 1<=policy.get("slow_hold_report_gap_seconds",10)<=300:
  raise ValueError("Invalid scheduler policy: slow_hold_report_gap_seconds")
 # Build-lesson candidates: how many different tasks within 30 days a key needs before it is suggested.
 if type(policy.get("candidate_tasks",3))is not int or not 1<=policy.get("candidate_tasks",3)<=50:
  raise ValueError("Invalid scheduler policy: candidate_tasks")
 for key,low,high in [("queue_pause_minutes",1,1440),("page_release_keep_seconds",7200,30*86400),("failed_scratch_retention_seconds",3600,30*86400),("cargo_download_retention_seconds",86400,90*86400),("registry_retention_seconds",3600,90*86400),("registry_keep_finished",0,500),("registry_high_water",100,950)]:
  if type(policy[key])is not int or not low<=policy[key]<=high:raise ValueError("Invalid task registry trim policy: "+key)
 for key,default,low,high in [("reserve_bytes",768*1024**2,256*1024**2,16*1024**3),("reserve_percent",10,5,50),("max_phases",8,1,16),("release_slots",2,0,15),("max_rust_checks",4,1,8),("max_parked",2,0,8),("memory_pressure_percent",5,1,50),("memory_pressure_headroom_factor",0,0,8)]:
  policy.setdefault(key,default)
  if type(policy[key])is not int or not low<=policy[key]<=high:raise ValueError("Invalid scheduler resource policy: "+key)
 if type(policy.get("concurrent_ui_preparation",False))is not bool:raise ValueError("Invalid UI preparation policy")
 if type(policy.get("component_indexing",False))is not bool:raise ValueError("Invalid component index policy")
 if type(policy.get("ui_file_reservations",False))is not bool:raise ValueError("Invalid UI reservation policy")
 if type(policy.get("max_ui_preparations",1))is not int or not 1<=policy.get("max_ui_preparations",1)<=2:raise ValueError("Invalid UI preparation limit")
 if policy["concurrent_ui_preparation"]and(policy["mode"]!="enforce"or not policy["component_indexing"]):raise ValueError("Concurrent UI preparation requires enforced scheduling and measured component indexing")
 if policy.get("ui_test_image")is not None and(not isinstance(policy["ui_test_image"],str)or not re.fullmatch(r"sha256:[a-f0-9]{64}",policy["ui_test_image"])):raise ValueError("UI test runtime requires a pinned image identity")
 ram=policy.get("package_ram_bytes",0);scratch=policy.get("package_tmpfs_bytes",0)
 if type(ram)is not int or type(scratch)is not int or not 0<=ram<=10_000_000_000 or not 0<=scratch<=8_000_000_000:raise ValueError("Invalid RAM packaging budget")
 if ram%os.sysconf("SC_PAGE_SIZE")or scratch%os.sysconf("SC_PAGE_SIZE"):raise ValueError("RAM packaging budgets must be memory-page aligned")
 if bool(ram)!=bool(scratch)or(ram and(scratch<256*1024**2 or scratch>ram-1024**3 or policy["mode"]!="enforce"or policy["reserve_percent"]<15)):raise ValueError("RAM packaging requires bounded scratch, enforced admission and fifteen percent host reserve")
 limits=memory_policy(policy);minimum=limits["compiler_memory_min_bytes"];default=limits["compiler_memory_default_bytes"];maximum=limits["compiler_memory_max_bytes"]
 if any(type(n)is not int or n%os.sysconf("SC_PAGE_SIZE")for n in (minimum,default,maximum))or not 1024**3<=minimum<=default<=maximum<=16*1024**3:raise ValueError("Invalid compiler memory policy")
 if type(limits["allow_live_memory_increase"])is not bool:raise ValueError("Invalid live memory policy")
 if limits["allow_live_memory_increase"]and(policy["mode"]!="enforce"or policy["reserve_percent"]<15):raise ValueError("Live memory increases require enforced admission and fifteen percent host reserve")
 if type(policy.get("package_cache_enabled",False))is not bool:raise ValueError("Invalid package cache policy")
 if type(policy.get("package_cache_auto_refresh",True))is not bool:raise ValueError("Invalid package cache policy: package_cache_auto_refresh")
 if policy.get("package_cache_enabled",False)and(policy["mode"]!="enforce"or policy["reserve_percent"]<15):raise ValueError("Persistent packaging requires enforced admission and fifteen percent reserve")
 for key,low,high in [("package_cache_download_workers",1,4),("package_cache_max_age_seconds",3600,30*86400),("package_cache_refresh_after_seconds",3600,30*86400),("package_cache_refresh_retry_seconds",60,86400),("install_release_grace_seconds",0,3600),("install_turn_seconds",0,3600),("package_cache_retention_seconds",3600,90*86400),("package_cache_max_bytes",1024**3,32*1024**3),("package_cache_prepare_memory_bytes",1024**3,6*1024**3)]:
  if type(policy.get(key))is not int or not low<=policy[key]<=high:raise ValueError("Invalid package cache policy: "+key)
 if policy["package_cache_prepare_memory_bytes"]%os.sysconf("SC_PAGE_SIZE"):raise ValueError("Package cache memory budget must be page aligned")
 if type(policy.get("task_aware_cleanup",False))is not bool:raise ValueError("Invalid Docker retention policy")
 for key,low,high in [("disk_min_free_bytes",1024**3,64*1024**3),("disk_grace_seconds",7200,30*86400),("disk_cleanup_batch",1,32),("rollback_keep_releases",1,64),("rollback_keep_archives",1,64)]:
  if type(policy.get(key))is not int or not low<=policy[key]<=high:raise ValueError("Invalid disk policy: "+key)
 # Age-based image cleanup (docker_retention.aged): 0 is off; otherwise 1 to 90 days.
 if type(policy.get("disk_image_max_age_seconds",0))is not int or policy.get("disk_image_max_age_seconds",0)and not 86400<=policy["disk_image_max_age_seconds"]<=90*86400:raise ValueError("Invalid disk policy: disk_image_max_age_seconds")
 # Test-skip shadow recording (executor.shadow_on): off by default; true traces and records every fresh-compile suite.
 if type(policy.get("test_skip_shadow",False))is not bool:raise ValueError("Invalid scheduler policy: test_skip_shadow")
 # Warm compile target kept in place (executor.warm_target_take): off by default, and then every release seeds a
 # private copy as before; when on, a slot older than warm_target_cold_rebuild_days (1-90) is rebuilt cold.
 if type(policy.get("warm_target_in_place",False))is not bool:raise ValueError("Invalid scheduler policy: warm_target_in_place")
 if type(policy.get("warm_target_cold_rebuild_days",7))is not int or not 1<=policy.get("warm_target_cold_rebuild_days",7)<=90:raise ValueError("Invalid scheduler policy: warm_target_cold_rebuild_days")
 # Kept compile folders for checks (executor.warm_check_take): 0 (default) is off and every check compiles cold as
 # before; N keeps up to N folders, one per recently checked task (about 2.5-4 GB each).
 if type(policy.get("warm_check_targets",0))is not int or not 0<=policy.get("warm_check_targets",0)<=32:raise ValueError("Invalid scheduler policy: warm_check_targets")
 # README "Early release work" (trial): "off" (default), "on" (stage 1, beside a then_release check) or "stacked"
 # (stage 2, for the release queued behind a running one); a release waits at most early_release_wait_seconds for
 # a running early job on its own inputs (0: never waits).
 if policy.get("early_release_work","off")not in("off","on","stacked"):raise ValueError("Invalid scheduler policy: early_release_work")
 # README "Checks wait for the sidekick": while a release compiles, a Rust check waits this long at most for the sidekick.
 if type(policy.get("checks_wait_for_sidekick",True))is not bool:raise ValueError("Invalid scheduler policy: checks_wait_for_sidekick")
 if type(policy.get("filtered_tests_on_sidekick",True))is not bool:raise ValueError("Invalid scheduler policy: filtered_tests_on_sidekick")
 if type(policy.get("checks_sidekick_wait_minutes",20))is not int or not 1<=policy.get("checks_sidekick_wait_minutes",20)<=60:raise ValueError("Invalid scheduler policy: checks_sidekick_wait_minutes")
 if type(policy.get("early_release_wait_seconds",300))is not int or not 0<=policy.get("early_release_wait_seconds",300)<=1800:raise ValueError("Invalid scheduler policy: early_release_wait_seconds")
 # Broker sidekick for the Rust test half (executor.sidekick_test_half); off unless the installation names one.
 # "remote_tests" is its name before the rename, still accepted so existing installation files load.
 for name in ("sidekick","remote_tests"):
  remote=policy.get(name,{"enabled":False})
  if not isinstance(remote,dict)or set(remote)-SIDEKICK_KEYS or type(remote.get("enabled"))is not bool or type(remote.get("trust_test_failures",True))is not bool:raise ValueError("Invalid broker sidekick policy")
  # Compile ahead of the next release on the sidekick (executor.compile_ahead, host._ahead_tick): "off" (default),
  # "observe" (compile ahead and compare, never adopt) or "on" (adopt an identical-key result).
  if remote.get("compile_ahead","off")not in("off","observe","on"):raise ValueError("Invalid broker sidekick policy: compile_ahead")
  if remote["enabled"]and(not re.fullmatch(r"[A-Za-z0-9.-]{1,253}",str(remote.get("host","")))or not re.fullmatch(r"[a-z_][a-z0-9_-]{0,31}",str(remote.get("user","")))
      or not all(isinstance(remote.get(k),str)and re.fullmatch(r"/etc/webagent/[A-Za-z0-9_./-]+",remote[k])and".."not in remote[k]for k in ("key","known_hosts"))):
   raise ValueError("Broker sidekick policy requires a host, a user and protected key paths under /etc/webagent")
  for key,low,high in (("pause_seconds",60,86400),("max_failures",1,20),("release_retry_seconds",10,3600),("release_retry_attempts",1,1000),("return_probe_seconds",0,3600),
      # Page tests there: runs at once, files at once in each (absent: as on this server), wait for a slot while this server is busy.
      ("page_tests_max",1,3),("page_test_files",1,8),("page_tests_wait_seconds",0,900)):
   if key in remote and(type(remote[key])is not int or not low<=remote[key]<=high):raise ValueError("Invalid broker sidekick policy: "+key)
 # Production releases (production.py): build on the sidekick or the main server, and the
 # main-server build's CPU and memory share.
 release=policy.get("production",{})
 if(not isinstance(release,dict)or set(release)-GROUP_KEYS["production"]
     or type(release.get("sidekick",True))is not bool
     or type(release.get("server_cpus",4))is not int or not 1<=release.get("server_cpus",4)<=64
     or type(release.get("server_memory_bytes",10*1024**3))is not int or not 2*1024**3<=release.get("server_memory_bytes",10*1024**3)<=256*1024**3):
  raise ValueError("Invalid production release policy")
 # Broker steward detector thresholds (docs/broker-steward.md "Detector"); an installation may override single keys.
 steward=policy.get("steward",{})
 if not isinstance(steward,dict):raise ValueError("Invalid steward policy")
 steward={**scheduler_defaults().get("steward",{}),**steward}
 if set(steward)-set(STEWARD_LIMITS):raise ValueError("Invalid steward policy: unknown key")
 for key,(low,high) in STEWARD_LIMITS.items():
  if key in steward and(type(steward[key])is not int or not low<=steward[key]<=high):raise ValueError("Invalid steward policy: "+key)
 policy["steward"]=steward
 timing=policy.get("audit_timing",{})
 if not isinstance(timing,dict):raise ValueError("Invalid audit_timing policy")
 timing={**scheduler_defaults().get("audit_timing",{}),**timing}
 if set(timing)-GROUP_KEYS["audit_timing"]:raise ValueError("Invalid audit_timing policy: unknown key")
 if timing.get("mode","auto")not in AUDIT_TIMING_MODES:raise ValueError("Invalid audit_timing policy: mode is auto, early or late")
 for key,(low,high) in AUDIT_TIMING_LIMITS.items():
  if key in timing and(type(timing[key])is not int or not low<=timing[key]<=high):raise ValueError("Invalid audit_timing policy: "+key)
 for key in AUDIT_TIMING_SWITCHES:
  if type(timing.get(key,True))is not bool:raise ValueError("Invalid audit_timing policy: "+key)
 policy["audit_timing"]=timing
 lane=policy.get("fast_lane",{})
 if not isinstance(lane,dict)or set(lane)-GROUP_KEYS["fast_lane"]:raise ValueError("Invalid fast_lane policy")
 lane={**scheduler_defaults()["fast_lane"],**lane}
 if lane["mode"]not in FAST_LANE_MODES:raise ValueError("Invalid fast_lane policy: mode is off, auto or always")
 for key in FAST_LANE_SWITCHES:
  if type(lane[key])is not bool:raise ValueError("Invalid fast_lane policy: "+key)
 for key,(low,high) in FAST_LANE_LIMITS.items():
  if type(lane[key])is not int or not low<=lane[key]<=high:raise ValueError("Invalid fast_lane policy: "+key)
 names=lane["always_tests"]
 if not isinstance(names,list)or not 1<=len(names)<=40 or any(not isinstance(n,str)or not re.fullmatch(r"[A-Za-z0-9_:]{3,80}",n)for n in names):
  raise ValueError("Invalid fast_lane policy: always_tests is 1 to 40 parts of test names")
 policy["fast_lane"]=lane
 for name,limits,switches in(("failed_release_hold",FAILED_HOLD_LIMITS,()),("time_limits",TIME_LIMITS,()),("lesson_hints",LESSON_HINT_LIMITS,()),("lesson_pruning",LESSON_PRUNING_LIMITS,("enabled",)),("build_settings_max",BUILD_SETTINGS_LIMITS,BUILD_SETTINGS_SWITCHES)):
  group=policy.get(name,{})
  if not isinstance(group,dict)or set(group)-set(limits)-set(switches):raise ValueError("Invalid "+name+" policy")
  group={**scheduler_defaults()[name],**group}
  for key,(low,high) in limits.items():
   if type(group[key])is not int or not low<=group[key]<=high:raise ValueError("Invalid "+name+" policy: "+key)
  for key in switches:
   if type(group[key])is not bool:raise ValueError("Invalid "+name+" policy: "+key)
  policy[name]=group
 reactions=policy.get("check_reactions",{})
 if not isinstance(reactions,dict)or set(reactions)-GROUP_KEYS["check_reactions"]:raise ValueError("Invalid check_reactions policy")
 reactions={**scheduler_defaults()["check_reactions"],**reactions}
 if any(type(reactions[key])is not bool for key in("hints","reuse_passed","affected_tests"))or type(reactions["split_areas"])is not int or not 2<=reactions["split_areas"]<=100\
    or type(reactions["more_time_percent"])is not int or not 0<=reactions["more_time_percent"]<=100:
  raise ValueError("Invalid check_reactions policy")
 policy["check_reactions"]=reactions
 # Merged releases (build-service/README.md "Merged releases"): off unless exactly true; 1 member turns merging off too.
 if type(policy.get("merge_queued_releases",False))is not bool:raise ValueError("Invalid scheduler policy: merge_queued_releases")
 if type(policy.get("early_confined",False))is not bool:raise ValueError("Invalid scheduler policy: early_confined")
 if type(policy.get("merge_precheck",False))is not bool:raise ValueError("Invalid scheduler policy: merge_precheck")
 if type(policy.get("merge_same_files",True))is not bool:raise ValueError("Invalid scheduler policy: merge_same_files")
 # README "Checks of several sessions together": the most waiting checks one build answers; 1 is off.
 if type(policy.get("check_merge_max_members",3))is not int or not 1<=policy.get("check_merge_max_members",3)<=6:raise ValueError("Invalid scheduler policy: check_merge_max_members")
 if type(policy.get("merge_precheck_here",True))is not bool:raise ValueError("Invalid scheduler policy: merge_precheck_here")
 if type(policy.get("merge_shared_build_files",False))is not bool:raise ValueError("Invalid scheduler policy: merge_shared_build_files")
 # README "Merge wait": 0 (off) or at most 900 s a lone release may wait for a declared release-when-passed check.
 if type(policy.get("merge_wait_seconds",0))is not int or not 0<=policy.get("merge_wait_seconds",0)<=900:raise ValueError("Invalid scheduler policy: merge_wait_seconds")
 if type(policy.get("merge_light_max_members",2))is not int or not 1<=policy.get("merge_light_max_members",2)<=4:raise ValueError("Invalid scheduler policy: merge_light_max_members")
 if type(policy.get("merge_unchecked_max_members",2))is not int or not 1<=policy.get("merge_unchecked_max_members",2)<=6:raise ValueError("Invalid scheduler policy: merge_unchecked_max_members")
 release_priority(policy)
 if type(policy.get("merge_max_members",4))is not int or not 1<=policy.get("merge_max_members",4)<=6:raise ValueError("Invalid scheduler policy: merge_max_members")
 # Broker install trial and automatic rollback (build-service/README.md "Install trial, stacking and automatic rollback").
 # Validated only: readers merge the reviewed defaults (lifecycle.install_safety), so the frozen live file stays as it was.
 safety=policy.get("install_safety",{})
 if not isinstance(safety,dict)or set(safety)-set(INSTALL_SAFETY_LIMITS):raise ValueError("Invalid install safety policy")
 for key,(low,high) in INSTALL_SAFETY_LIMITS.items():
  if key!="trial_ui_fixture"and key in safety and(type(safety[key])is not int or not low<=safety[key]<=high):raise ValueError("Invalid install safety policy: "+key)
 fixture=safety.get("trial_ui_fixture","web/x.test.mjs")
 if not isinstance(fixture,str)or not re.fullmatch(r"(web|ui)/[A-Za-z0-9_./-]{1,200}\.(mjs|js|test\.cjs)",fixture)or ".." in fixture:raise ValueError("Invalid install safety policy: trial_ui_fixture")
 for name,x in inner.items():
  path,key=name.rsplit(".",1);settings_group(policy,path)[key]=x
 v["scheduler"]=policy
 # Legacy installations retain their prior budget until an explicit operator reconfiguration.
 v.setdefault("api_pids_limit",256)
 if type(v["api_pids_limit"])is not int or not 256<=v["api_pids_limit"]<=4096:
  raise ValueError("API process/thread budget must be an integer from 256 through 4096")
 if not re.fullmatch(r"[a-z][a-z0-9_-]{0,47}",v.get("instance","")):raise ValueError("Invalid instance ID")
 account=pwd.getpwnam(v.get("service_account","webagent-build"));owner=pwd.getpwnam(v.get("source_owner",account.pw_name))
 if account.pw_uid==0 or owner.pw_uid==0:raise ValueError("Non-root service and source identities required")
 v.update(service_uid=account.pw_uid,service_gid=account.pw_gid,service_home=account.pw_dir,source_uid=owner.pw_uid)
 # The app's /state folder sits beside the checkout once it moves; legacy configs keep it inside.
 v.setdefault("app_state_root",str(Path(str(v.get("checkout_root")))/"data"))
 for k in ("checkout_root","state_root","workspace_root","runtime_root","app_state_root","install_root","service_dir","worker_control"):
  raw=v.get(k)
  if not isinstance(raw,str) or not raw.startswith("/") or ".." in Path(raw).parts or any(c in raw for c in "\n\r\0,:") or any(c.isspace() for c in raw) or str(Path(raw))!=raw:raise ValueError("Invalid installation path: "+k)
  cursor=Path(raw)
  while cursor!=cursor.parent:
   if cursor.is_symlink():raise ValueError("Symlink installation path: "+k)
   cursor=cursor.parent
 for k in ("app_uid","app_gid","worker_uid","worker_gid"):
  if type(v.get(k)) is not int or not 1<=v[k]<=2147483647:raise ValueError("Invalid container identity")
 if v["app_uid"]==v["service_uid"]:raise ValueError("App and service identities must differ")
 if tuple(v[k] for k in ("app_uid","app_gid","worker_uid","worker_gid"))!=(1100,1100,1103,1100):raise ValueError("Container identities must match the pinned image")
 # gate_container is retired (the publication-size gate runs in the app) and still accepted.
 for k in ("api_container","loop_container"):
  if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,80}",v.get(k,"")) or v[k] in {"webagent","webagent-dev-v2"}:raise ValueError("Invalid or excluded container target")
 if v["api_container"]==v["loop_container"]:raise ValueError("Distinct container targets required")
 if type(v.get("port")) is not int or not 1<=v["port"]<=65535:raise ValueError("Invalid port")
 import ipaddress
 ipaddress.ip_address(v.get("bind_address",""))
 from urllib.parse import urlsplit
 origin=urlsplit(v.get("public_origin",""))
 if origin.scheme not in {"http","https"} or not origin.netloc or origin.username or origin.password or origin.path not in {"","/"} or origin.query or origin.fragment:raise ValueError("Invalid origin")
 return v
def defaults(root=None):
 """Keep legacy installation defaults; resource changes require protected operator configuration."""
 root=Path(root or Path(__file__).resolve().parent.parent)
 try:user=pwd.getpwuid(os.getuid()).pw_name if os.getuid()!=0 else "webagent-build"
 except KeyError:user="webagent-build"
 install=Path("/var/lib/webagent/development/build-service")
 return dict(scheduler=scheduler_defaults(),api_pids_limit=256,instance="development",checkout_root=str(root),service_account=user,source_owner=user,state_root=str(root/"build-jobs"),workspace_root=str(root/"workspaces"),runtime_root=str(root/"runtime/build"),app_state_root=str(root/"data"),install_root=str(install),service_dir=str(install/"releases/bootstrap"),app_uid=1100,app_gid=1100,worker_uid=1103,worker_gid=1100,api_container="webagent-dev-v3",loop_container="webagent-dev-v3-loop",bind_address="127.0.0.1",port=8081,public_origin="http://127.0.0.1:8081",worker_control="/var/lib/webagent-v3-build-worker/control.sock")
def layout(c):
 """Host folder for each app container mount point. The gate's sockets live beside runtime/.

 Missing keys take the legacy places inside the checkout, as validate() does.
 """
 checkout=Path(c["checkout_root"])
 runtime=Path(c.get("runtime_root") or checkout/"runtime/build").parent
 return {"/code":str(checkout),"/state":str(c.get("app_state_root") or checkout/"data"),
  "/workspaces":str(c.get("workspace_root") or checkout/"workspaces"),
  "/runtime":str(runtime),"/runtime/gate":str(runtime.parent/"gate-runtime")}
# Checks leave the last release_slots build slots while a release is due (README "Release priority",
# host.py Broker._release_wants_slot, #426; at most half of max_phases take effect); 0 lets checks take every
# slot, as before.
SCHEDULER_KEYS|=frozenset({"release_slots"})
def load(path=None,newer_keys=True):
 """The installed settings. Starting tolerates scheduler keys of a newer release (newer_keys=True, named once);
 checking a hand edit passes newer_keys=() so an unknown key, a typo included, is refused (lifecycle.py validate)."""
 path=path or os.environ.get("WEBAGENT_BUILD_CONFIG")
 if path:
  target=Path(path)
  if target.is_symlink():raise PermissionError("Symlink configuration")
  fd=os.open(target,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
  try:
   before=os.fstat(fd)
   if not stat.S_ISREG(before.st_mode) or before.st_nlink!=1 or before.st_uid!=0 or before.st_mode&0o022 or before.st_size>16384:raise PermissionError("Root-owned bounded configuration required")
   raw=os.read(fd,16385);after=os.fstat(fd)
   if (before.st_ino,before.st_size,before.st_mtime_ns,before.st_ctime_ns)!=(after.st_ino,after.st_size,after.st_mtime_ns,after.st_ctime_ns):raise ValueError("Configuration raced an edit")
   # The installed file may hold scheduler keys of a newer release (a revert, an older installer): start anyway and
   # say once which keys this release ignores, instead of a broker that refuses to start (12-21).
   value=validate(json.loads(raw),newer_keys=newer_keys)
   if NEWER_KEYS_SEEN and not getattr(load,"named",None):
    load.named=True
    print("build-service config: scheduler keys this release does not read are ignored (a newer release wrote them): "
          +", ".join(sorted(NEWER_KEYS_SEEN)),file=sys.stderr,flush=True)
   return value
  finally:os.close(fd)
 # Source-only CLI/test defaults; installed services receive protected config.
 v=defaults();uid=os.getuid() or Path(v["checkout_root"]).stat().st_uid
 v.update(service_uid=uid,service_gid=os.getgid(),source_uid=Path(v["checkout_root"]).stat().st_uid,service_home=str(Path(v["checkout_root"])))
 return v
# Which settings a running broker takes from the edited file (README "Live settings"; host.py Broker.adopt_settings).
# Read once when a step starts or at each decision, so a change between two steps is harmless.
ADOPT_KEYS=LIVE_KEYS|frozenset({"max_phases","release_slots","max_rust_checks","max_parked","max_ui_preparations",
 "memory_pressure_percent","memory_pressure_headroom_factor","reserve_bytes","reserve_percent","cargo_build_jobs","early_confined","early_confined_jobs",
 "ui_test_concurrency","page_test_lanes","page_tests_follow_live","release_cpu_shares","cpu_floor_millis","cpu_phase_weights","phase_pids_limit","test_skip_shadow",
 "warm_target_cold_rebuild_days","warm_check_targets","disk_min_free_bytes","disk_grace_seconds","disk_cleanup_batch",
 "rollback_keep_releases","rollback_keep_archives","disk_image_max_age_seconds","package_cache_auto_refresh","package_cache_refresh_after_seconds","package_cache_refresh_retry_seconds",
 "package_cache_download_workers","package_cache_max_age_seconds","package_cache_retention_seconds","package_cache_max_bytes",
 "install_release_grace_seconds","install_turn_seconds","install_drain_seconds","park_after_minutes","orphan_after_seconds","closeout_grace_seconds",
 "registry_retention_seconds","registry_keep_finished","registry_high_water","housekeeping_full_seconds","retention_days",
 "check_reactions","filtered_test_threads","queue_pause_minutes","slow_hold_seconds","slow_hold_report_gap_seconds","candidate_tasks","cancelled_draft_keep_seconds","page_release_keep_seconds",
 "failed_scratch_retention_seconds","cargo_download_retention_seconds","boot_read_seconds","steward","audit_timing","fast_lane","failed_release_hold","build_settings_max","time_limits","lesson_hints","lesson_pruning",
 "install_safety","production","checks_wait_for_sidekick","checks_sidekick_wait_minutes","filtered_tests_on_sidekick"})
# One job must see one value from start to end (thread counts are part of a kept test result's identity, the others say
# where its compile folder comes from and goes back to): taken over at a moment when no job runs.
IDLE_KEYS=frozenset({"test_threads","suite_side_threads","warm_target_in_place"})
# scheduler.sidekick: which machine it is, and with which key, only changes with a restart; its other values are live.
SIDEKICK_FIXED=frozenset({"enabled","host","user","key","known_hosts"})
# What the root resource helper takes over itself, from the same file (resource_control.Control.refresh).
HELPER_KEYS=frozenset({"rollback_keep_releases","rollback_keep_archives","reserve_bytes","reserve_percent","disk_min_free_bytes","disk_grace_seconds","disk_cleanup_batch",
 "disk_image_max_age_seconds","cancelled_draft_keep_seconds"})
def how_applied(key):
 """"live", "between jobs" or "restart": when a running broker takes an edited value over."""
 if key in ADOPT_KEYS or key in RESOURCE_KEYS or key=="sidekick":return "live"
 return "between jobs"if key in IDLE_KEYS else"restart"
def restart_view(value):
 """The part of an installation config that only a broker restart changes; two equal views differ in live settings only."""
 policy={k:v for k,v in(value.get("scheduler")or{}).items()if how_applied(k)=="restart"}
 side=(value.get("scheduler")or{}).get("sidekick")
 if isinstance(side,dict):policy["sidekick"]={k:v for k,v in side.items()if k in SIDEKICK_FIXED}
 return {**{k:v for k,v in value.items()if k!="scheduler"},"scheduler":policy}
def adoption(current,fresh):
 """What an edited config (both validated) changes: {"live": {key: value}, "between_jobs": {key: value},
 "resource": bool (CPU and memory policy, which needs the helper's agreement), "restart": [names]}."""
 old,new=current.get("scheduler")or{},fresh.get("scheduler")or{}
 changed=sorted(k for k in new if old.get(k)!=new[k])
 live={k:new[k]for k in changed if k in ADOPT_KEYS}
 restart=[k for k in changed if how_applied(k)=="restart"]+sorted("scheduler."+k for k in old if k not in new and how_applied(k)=="restart")
 restart+=sorted(k for k in set(current)|set(fresh)if k!="scheduler"and current.get(k)!=fresh.get(k))
 if "sidekick"in changed:
  was=old.get("sidekick")if isinstance(old.get("sidekick"),dict)else{}
  side={**{k:v for k,v in new["sidekick"].items()if k not in SIDEKICK_FIXED},**{k:v for k,v in was.items()if k in SIDEKICK_FIXED}}
  if side!=was:live["sidekick"]=side
  if any(was.get(k)!=new["sidekick"].get(k)for k in SIDEKICK_FIXED):restart.append("sidekick (its machine or key)")
 return {"live":live,"between_jobs":{k:new[k]for k in changed if k in IDLE_KEYS},"resource":any(k in RESOURCE_KEYS for k in changed),"restart":restart}
