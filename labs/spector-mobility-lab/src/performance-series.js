// A series is local to the open Performance view. The existing private Lab
// queue remains authoritative. No timer can submit a second copy of a run.
import {configure,ownEqual,active} from './contracts.js';
import {RECIPE_FORMAT,validateRecipe} from './recipe.js';
import {registryValid} from './overview.js';

export const scales=new Map([[1000,43],[10000,425],[100000,4250],[1000000,42500]]);
export function makeLoad(base,config,size){
  if(!scales.has(size)||!config?.commercial?.defaults||!config?.twin?.defaults||
    !Number.isSafeInteger(config.max_requests)||!Number.isSafeInteger(config.max_fleet)||
    size>config.max_requests||scales.get(size)>config.max_fleet)throw new Error('Unsupported workload');
  const name=size===1000000?base.name:'Riyadh · '+size.toLocaleString('en-US')+' requests';
  const scenario=configure(base,{name,seed:42,requests:size,fleet:scales.get(size)});
  const {format,...plan}=validateRecipe({format:RECIPE_FORMAT,scenario,
    twin:config.twin.defaults,commercial:config.commercial.defaults},config);
  return plan;
}

export function createSeries({submit,uuid,notify,available}){
  let job=null;
  const state=()=>job&&({phase:job.phase,count:job.count,done:job.done,id:job.pending?.run_id??null});
  function matches(j,r){
    return r.run_id===j.pending.run_id&&r.submitted_build===j.build&&
      r.fleet_size===scales.get(j.size)&&r.total_requests===j.size&&r.seed===j.plan.scenario.seed&&
      r.scenario_name===j.plan.scenario.name&&r.benchmark==null&&r.generation==null&&r.spatial==null&&
      ownEqual(r.twin,j.plan.twin)&&ownEqual(r.commercial,j.plan.commercial)&&
      (!j.digest||j.digest===r.scenario_sha256);
  }
  function stop(){if(job){job=null;notify();}}
  async function send(j){
    if(job!==j||j.phase==='posting')return;
    if(!available()){stop();return;}
    if(!j.pending)j.pending={...j.plan,run_id:uuid()};
    j.phase='posting';notify();
    try{
      const row=await submit(j.pending);
      if(job!==j)return;
      if(!registryValid([row],1)||!matches(j,row))throw new Error('Inconsistent acknowledgement');
      j.digest=row.scenario_sha256;
      j.phase='waiting';
      notify(row);
    }catch(e){
      if(job!==j)return;
      // Lost acknowledgements retain the exact payload and idempotency key.
      // Validation and admission failures require an explicit new review.
      j.phase=e?.status===0||e?.status>=500?'uncertain':'failed';
      notify();
    }
  }
  function start(plan,size,count,build){
    if(job||!scales.has(size)||![1,3,5].includes(count)||!available())return false;
    job={plan:structuredClone(plan),size,count,done:0,pending:null,build,phase:'ready'};
    void send(job);return true;
  }
  function observe(rows){
    const j=job;
    if(!j||!['waiting','uncertain'].includes(j.phase))return;
    const row=rows.find(r=>r.run_id===j.pending.run_id);
    if(!row&&j.phase==='uncertain')return;
    if(!row||!registryValid([row],1)||!matches(j,row)||row.cancellation_requested!==false||row.error_code!==null){
      j.phase='failed';notify();return;
    }
    if(active(row)){j.digest=row.scenario_sha256;j.phase='waiting';return;}
    if(row.status!=='completed'||row.execution_build!==j.build||row.processed_requests!==j.size){
      j.phase='failed';notify();return;
    }
    j.digest=row.scenario_sha256;
    j.done++;
    if(j.done===j.count){job=null;notify();return;}
    j.pending=null;j.phase='ready';void send(j);
  }
  return {start,observe,state,stop,retry(){if(job?.phase==='uncertain')void send(job);}};
}
