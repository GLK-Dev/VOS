"""E.5 benchmark gate: do local embeddings beat VOS (FTS5 + RepoMap) on the gold suite?

Throwaway-style experiment kept for reproducibility. It embeds every gold corpus file and every
gold/negative query through an OpenAI-compatible `/v1/embeddings` endpoint (for example LM Studio),
then scores three rankings against the frozen labels:

  vos  - the VOS top files from `vos benchmark gold --json`
  emb  - cosine similarity only
  rrf  - reciprocal rank fusion (k=60) of vos + emb, cut to the VOS result count

It also reports how well a single cosine threshold separates positive queries from negatives.

Usage:
  vos benchmark gold --suite bench/gold/suite.yaml --json > gold.json
  python bench/experiments/embeddings_gate.py . gold.json ggml-org/text-embedding-embeddinggemma-300m
  python bench/experiments/embeddings_gate.py . gold.json text-embedding-nomic-embed-text-v1.5

Requires PyYAML. The endpoint defaults to http://localhost:1234 (override with VOS_EMBED_URL).
"""
import json, sys, os, math, urllib.request, yaml
repo, goldjson, model = sys.argv[1], sys.argv[2], sys.argv[3]
URL = os.environ.get("VOS_EMBED_URL", "http://localhost:1234").rstrip("/") + "/v1/embeddings"
suite = yaml.safe_load(open(os.path.join(repo, "bench/gold/suite.yaml"), encoding="utf-8"))
rep = json.load(open(goldjson, encoding="utf-8"))
gemma = "gemma" in model
def qfmt(q): return f"task: search result | query: {q}" if gemma else f"search_query: {q}"
def dfmt(path, t): return f"title: {path} | text: {t}" if gemma else f"search_document: {path}\n{t}"
def embed(texts):
    out=[]
    for i in range(0,len(texts),16):
        body=json.dumps({"model":model,"input":texts[i:i+16]}).encode()
        req=urllib.request.Request(URL,body,{"Content-Type":"application/json"})
        d=json.load(urllib.request.urlopen(req,timeout=300))
        out+= [x["embedding"] for x in sorted(d["data"],key=lambda x:x["index"])]
    return out
def norm(v):
    n=math.sqrt(sum(x*x for x in v)) or 1; return [x/n for x in v]
def cos(a,b): return sum(x*y for x,y in zip(a,b))
proj={p["name"]:os.path.join(repo,"bench/gold",p["path"]) for p in suite["projects"]}
docs={}
for name,root in proj.items():
    files=[]
    for dp,_,fs in os.walk(root):
        for f in fs:
            p=os.path.join(dp,f); rel=os.path.relpath(p,root).replace("\\","/")
            files.append((rel,open(p,encoding="utf-8",errors="replace").read()[:6000]))
    vecs=embed([dfmt(r,t) for r,t in files])
    docs[name]=[(r,norm(v)) for (r,_),v in zip(files,vecs)]
vos={c["id"]:c["top_files"] for run in rep["vos_runs"] for c in run["cases"]}
K=5
def metrics(ranked,gold):
    rr=next((1/(i+1) for i,f in enumerate(ranked) if f in gold),0.0)
    top=ranked[:K]; tp=len(set(top)&set(gold))
    p=tp/len(top) if top else 0; r=tp/len(gold)
    f1=2*p*r/(p+r) if p+r else 0
    return rr,f1,r
rows={"vos":[],"emb":[],"rrf":[]}
qs=[c["query"] for c in suite["cases"]]+[n["query"] for n in suite.get("negatives",[])]
qv=[norm(v) for v in embed([qfmt(q) for q in qs])]
posmax=[];negmax=[]
for i,c in enumerate(suite["cases"]):
    sims=sorted(((cos(qv[i],v),r) for r,v in docs[c["project"]]),reverse=True)
    posmax.append(sims[0][0])
    emb=[r for _,r in sims]
    v=vos[c["id"]]
    score={}
    for lst in (v,emb):
        for rank,f in enumerate(lst): score[f]=score.get(f,0)+1/(60+rank+1)
    # hybrid keeps VOS cutoff length (VOS decides how many), embeddings + VOS decide order/membership
    rrf=[f for f,_ in sorted(score.items(),key=lambda x:-x[1])][:max(len(v),1)]
    g=c["gold_files"]
    for k,l in (("vos",v),("emb",emb),("rrf",rrf)): rows[k].append(metrics(l,g))
    if metrics(emb,g)[0]<1 or metrics(rrf,g)[1]!=metrics(v,g)[1]:
        print(f"  {c['id']}: emb top3={emb[:3]} rrf={rrf}")
for j,n in enumerate(suite.get("negatives",[])):
    i=len(suite["cases"])+j
    negmax.append(max(cos(qv[i],v) for _,v in docs[n["project"]]))
for k,rs in rows.items():
    m=[sum(x[t] for x in rs)/len(rs) for t in range(3)]
    print(f"{model} {k:4s} MRR {m[0]:.3f} F1@5 {m[1]:.3f} recall@5 {m[2]:.3f}")
print(f"max-cos positives min {min(posmax):.3f} mean {sum(posmax)/len(posmax):.3f}; negatives max {max(negmax):.3f} mean {sum(negmax)/len(negmax):.3f}")
best=max(range(101),key=lambda t: sum(p>=t/100 for p in posmax)+sum(n<t/100 for n in negmax))
print(f"best single threshold {best/100:.2f}: positives kept {sum(p>=best/100 for p in posmax)}/{len(posmax)}, negatives rejected {sum(n<best/100 for n in negmax)}/{len(negmax)}")
