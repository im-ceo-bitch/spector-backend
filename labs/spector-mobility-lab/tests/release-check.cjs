'use strict';
// Read-only acceptance for a private, trusted loopback Lab installation.
// No browser, proxy, redirects, cookies, registry data, external tools or writes.
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');

const env = process.env;
const token = env.SPECTOR_LAB_TOKEN;
const build = env.SPECTOR_LAB_BUILD_ID;
const root = path.resolve(__dirname, '..');
const mime = {
  '.js':'text/javascript', '.css':'text/css', '.ttf':'font/ttf',
  '.woff':'font/woff', '.woff2':'font/woff2', '.webp':'image/webp', '.png':'image/png',
};
const expectedCsp = [
  "default-src 'none'", "script-src 'self'", "style-src 'self'",
  "connect-src 'self'", "img-src 'self'", "font-src 'self'",
  "base-uri 'none'", "form-action 'self'", "frame-ancestors 'none'",
];
const maxBytes = 8 * 1024 * 1024;

// Only fixed labels and allowlisted static filenames can reach diagnostics.
// Exceptions may contain credentials, configuration or partial HTTP bodies.
let step = 'startup';
function check(condition) {
  if (!condition) throw new Error('Lab release check failed');
}

function preflight() {
  step = 'explicit sandbox opt-in';
  check(env.SPECTOR_LAB_MODE === 'sandbox' &&
    (env.LAB_RELEASE_CHECK === 'yes' || env.LAB_QA_DISPOSABLE === 'yes'));
  step = 'exact literal loopback origin and bind address';
  const match = /^http:\/\/127\.0\.0\.1:([1-9][0-9]{0,4})$/.exec(env.LAB_QA_ORIGIN ?? '');
  check(match && +match[1] <= 65535 && env.SPECTOR_LAB_BIND === '127.0.0.1:' + match[1]);
  step = 'private credentials and expected versioned build';
  check(/^[a-f0-9]{64}$/i.test(token ?? ''));
  check(/^[a-z0-9][a-z0-9._+-]{0,127}$/i.test(build ?? '') &&
    !/^(?:unknown|unversioned(?:-local-build)?)$/i.test(build));
  return +match[1];
}

function read(port, resource, authorized) {
  const headers = authorized ? {Authorization:'Bearer ' + token} : {};
  return new Promise((resolve,reject) => {
    const req = http.get({
      hostname:'127.0.0.1', port, path:resource, headers,
      agent:false, proxyEnv:{}, signal:AbortSignal.timeout(8000),
    }, response => {
      const chunks = [];
      let size = 0;
      response.on('error',reject);
      response.on('data', chunk => {
        size += chunk.length;
        if (size > maxBytes) response.destroy(new Error('Oversized response'));
        else chunks.push(chunk);
      });
      response.on('end',() => resolve({response, body:Buffer.concat(chunks)}));
    });
    req.on('error',reject);
  });
}

const mapHostCsp=[
  "default-src 'none'", "sandbox allow-scripts", "frame-src blob:",
  "script-src 'unsafe-inline' 'wasm-unsafe-eval' blob: data:", "style-src 'unsafe-inline'",
  "img-src data: blob:", "font-src data:", "worker-src blob: data:", "connect-src blob: data:",
  "base-uri 'none'", "form-action 'none'", "frame-ancestors 'self'"
];
function verifyHeaders(headers,resource) {
  const host=resource==='/maps-host.html';
  check(headers['cache-control'] === 'private, no-store');
  check(headers['referrer-policy'] === 'no-referrer');
  check(headers['x-frame-options'] === (host?'SAMEORIGIN':'DENY'));
  check(headers['x-content-type-options'] === 'nosniff');
  check(!['set-cookie','location','access-control-allow-origin','access-control-allow-credentials']
    .some(key => Object.hasOwn(headers,key)));
  const csp = (headers['content-security-policy'] ?? '').split(';').map(s => s.trim()).filter(Boolean);
  const policy=host?mapHostCsp:resource==='/'?[...expectedCsp,"frame-src 'self'"]:expectedCsp;
  check(csp.length===policy.length && policy.every(d=>csp.includes(d)));
  const permissions = (headers['permissions-policy'] ?? '').split(',').map(s => s.trim());
  check(['camera=()','microphone=()','geolocation=()'].every(d => permissions.includes(d)));
}

async function verify(port, resource, contentType, status = 200, authorized = false) {
  // An exact route check keeps the token out of all public asset requests.
  check(!authorized || resource === '/v1/lab/config');
  step = resource + ' response';
  const {response,body} = await read(port,resource,authorized);
  check(response.complete && response.statusCode === status && body.length > 0);
  step = resource + ' content type';
  check(response.headers['content-type']?.split(';')[0].trim() === contentType);
  step = resource + ' response headers';
  verifyHeaders(response.headers,resource);
  step = resource + ' reflected credential check';
  for (const secret of [token,env.SPECTOR_LAB_DATABASE_URL].filter(Boolean)) {
    check(!body.includes(secret) && !response.rawHeaders.join('\n').includes(secret));
  }
  if (status === 401) {
    step = resource + ' bearer challenge';
    check(response.headers['www-authenticate'] === 'Bearer' && JSON.parse(body).code === 'unauthorized');
  }
  return body;
}

function localFile(...parts) {
  const file = path.join(root,...parts);
  const stat = fs.lstatSync(file);
  check(stat.isFile() && stat.size > 0 && stat.size <= maxBytes);
  return fs.readFileSync(file);
}

function localAssets() {
  const assets = new Map();
  for (const dir of ['src','assets']) {
    const location = path.join(root,dir);
    check(fs.lstatSync(location).isDirectory());
    for (const name of fs.readdirSync(location).sort()) {
      const type = mime[path.extname(name)];
      if (!type) continue;
      check(/^[a-z0-9_-]+\.[a-z0-9]+$/i.test(name) && !assets.has(name));
      assets.set(name,{type,bytes:localFile(dir,name)});
    }
  }
  const licenses = ['CupertinoIcons','inter','noto-sans-arabic']
    .map(name=>localFile('assets',name+'-LICENSE.txt').toString('utf8'));
  assets.set('licenses.txt',{type:'text/plain',bytes:Buffer.from(licenses.join('\n\n'))});
  return assets;
}

async function verifyStatic(port) {
  const page = await verify(port,'/','text/html');
  step = 'matching shell and locked workspace';
  check(page.equals(localFile('index.html')));
  const markup = page.toString('utf8');
  check(/<input\b(?=[^>]*type="password")(?=[^>]*id="token")(?=[^>]*autocomplete="off")[^>]*>/.test(markup));
  check(/<div id="workspace"[^>]* hidden>/.test(markup) && markup.includes('id="gate"'));
  check(markup.includes('src="/assets/app.js"') && markup.includes('href="/assets/styles.css"'));
  for (const name of ['overview','studio','twin','experiment','performance','history','maps']) {
    check(markup.includes('data-view="'+name+'"'));
  }
  check(/data-view="(?:report|evidence)"/.test(markup));
  step = 'SPECTOR Labs identity and evidence stylesheet';
  check(markup.includes('aria-label="SPECTOR Labs"') && markup.includes('href="/assets/evidence.css"'));
  const logos = ['spector-symbol-light.png','spector-symbol-dark.png','spector-word-light.png','spector-word-dark.png'];
  for (const name of logos) check(markup.includes('src="/assets/'+name+'"'));
  const host=await verify(port,'/maps-host.html','text/html');
  check(host.equals(localFile('maps-host.html')) && host.includes('sandbox="allow-scripts"'));
  step = 'local asset inventory';
  const assets = localAssets();
  for (const required of ['app.js','locales.js','maps.js','maps.css','styles.css','evidence.js','evidence-data.js','evidence-bundle.js',
    'evidence.css',...logos,'inter-cyrillic-regular.woff','inter-cyrillic-bold.woff','inter.woff2','noto-sans-arabic.woff2','CupertinoIcons.ttf']) {
    step = 'required local asset ' + required;
    check(assets.has(required));
  }
  step = 'evidence module import';
  check(assets.get('app.js').bytes.includes('./evidence.js'));
  for (const [name,{type,bytes}] of assets) {
    const remote = await verify(port,'/assets/'+name,type);
    step = 'static release byte match for ' + name;
    check(remote.equals(bytes));
  }
  return assets.size;
}

async function main() {
  const port = preflight();
  const count = await verifyStatic(port);
  for (const resource of ['/v1/lab/runs','/v1/lab/config']) {
    await verify(port,resource,'application/json',401);
  }
  const config = JSON.parse(await verify(port,'/v1/lab/config','application/json',200,true));
  step = 'expected build and private Lab API version';
  check(config.api_version === 1 && config.build === build && config.runtime_mode === 'sandbox');
  step = 'synthetic workload and engine capabilities';
  check(config.scenario_kind === 'assumed' && config.generator?.data_mode === 'synthetic' &&
    config.generator.partner_replay_enabled === false && config.generator.hour_count === 24 &&
    /^[a-f0-9]{64}$/.test(config.generator.catalog_sha256 ?? ''));
  check(config.benchmark?.version === 1 && config.benchmark.available === true &&
    config.benchmark.operator_baseline_available === false &&
    config.benchmark.core_contract === 'core05-cardinality-eta-age-v1' &&
    config.benchmark.baseline_version === 'greedy-nearest-eta-arrival-v1' &&
    config.benchmark.max_requests === 200000 && config.benchmark.max_seeds === 12);
  check(config.commercial?.version === 1 && config.commercial.currency === 'SAR' &&
    config.twin?.version === 1 && config.spatial?.version === 1);
  check(Array.isArray(config.presets) && ['riyadh-airport','jeddah-makkah','million-requests']
    .every(name => config.presets.includes(name)));
  step = 'admission and resource limits';
  check(config.max_workers === 1 && config.max_pending === 8 && config.max_retained === 128 &&
    config.max_requests === 1000000 && config.max_fleet === 100000);
  step = 'spatial mode';
  check(config.spatial.available === false ? config.spatial.network === null :
    config.spatial.available === true && /^[a-f0-9]{64}$/.test(config.spatial.network?.network_sha256 ?? ''));
  console.log('PASS private Lab release check ·', count, 'assets match · headers, authentication, build, synthetic configuration and queue limits');
  console.log('GET only · no private runs retrieved · worker liveness and deployment remain separate checks');
}

main().catch(() => {
  console.error('FAIL private Lab release check at',step);
  process.exitCode = 1;
});
