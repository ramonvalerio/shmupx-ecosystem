import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

async function sourceUrl(url) {
  const source = await readFile(url, "utf8");
  let { outputText } = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 } });
  const specifiers = new Set([...outputText.matchAll(/\bfrom\s+"(\.{1,2}\/[^"]+)"/g)].map((match) => match[1]));
  for (const specifier of specifiers) {
    const dependency = new URL(specifier.endsWith(".ts") ? specifier : `${specifier}.ts`, url);
    outputText = outputText.replaceAll(`"${specifier}"`, `"${await sourceUrl(dependency)}"`);
  }
  return `data:text/javascript;base64,${Buffer.from(outputText).toString("base64")}`;
}
async function sourceModule(path) {
  return import(await sourceUrl(new URL(path, import.meta.url)));
}
const { GamepadNavigationInput } = await sourceModule("../src/components/navigationInput.ts");
const { defaultDashboard, validateDashboard, reorderPanel } = await sourceModule("../src/components/dashboardState.ts");
const { romsFor, setRomList, systemFor } = await sourceModule("../src/data/emulatorRoms.ts");
function pad(buttons = [], axes = [0, 0]) { return { buttons: Array.from({ length: 16 }, (_, index) => ({ pressed: buttons.includes(index) })), axes }; }

test("held confirmation cannot activate a control on entry or after focus recovery", () => {
  const input = new GamepadNavigationInput();
  assert.equal(input.read(pad([0]), 0), null);
  assert.equal(input.read(pad([0]), 1000), null);
  input.read(pad(), 1100);
  assert.equal(input.read(pad([0]), 1200), "confirm");
  assert.equal(input.read(pad([0]), 5000), null);
  input.reset();
  assert.equal(input.read(pad([0]), 6000), null);
  input.read(pad(), 6100);
  assert.equal(input.read(pad([0]), 6200), "confirm");
});
test("directional repeat has an initial delay and back never repeats", () => {
  const input = new GamepadNavigationInput();
  input.read(pad(), 0);
  assert.equal(input.read(pad([15]), 10), "right");
  assert.equal(input.read(pad([15]), 409), null);
  assert.equal(input.read(pad([15]), 410), "right");
  assert.equal(input.read(pad([15]), 569), null);
  assert.equal(input.read(pad([15]), 570), "right");
  input.read(pad(), 600);
  assert.equal(input.read(pad([1]), 700), "back");
  assert.equal(input.read(pad([1]), 1700), null);
});
test("START is read once per press and wins over the other buttons", () => {
  const input = new GamepadNavigationInput();
  input.read(pad(), 0);
  assert.equal(input.read(pad([9, 0]), 10), "start");
  assert.equal(input.read(pad([9, 0]), 2000), null);
  input.read(pad(), 2100);
  assert.equal(input.read(pad([9]), 2200), "start");
});
test("stick dead zone filters drift and supports all directions", () => {
  const input = new GamepadNavigationInput();
  assert.equal(input.read(pad([], [0.4, -0.4]), 0), null);
  assert.equal(input.read(pad([], [-0.8, 0]), 1), "left");
  input.read(pad(), 2);
  assert.equal(input.read(pad([], [0, -0.8]), 3), "up");
  input.read(pad(), 4);
  assert.equal(input.read(pad([], [0, 0.8]), 5), "down");
});
test("invalid saved dashboard layouts fall back instead of losing panels", () => {
  const valid = defaultDashboard();
  assert.deepEqual(validateDashboard(valid), valid);
  for (const value of [null, {}, [], valid.slice(1), [...valid.slice(0, 4), valid[0]], valid.map((p) => ({ ...p, height: Infinity })), valid.map((p) => ({ ...p, height: 900 })), valid.map((p) => ({ ...p, wide: "yes" })), valid.map((p) => ({ ...p, id: "unknown" }))]) assert.equal(validateDashboard(value), null);
});
test("moving a dashboard panel preserves its size and the remaining panel order", () => {
  const before = defaultDashboard();
  const after = reorderPanel(before, "performance", 3);
  assert.deepEqual(after.map((p) => p.id), ["games", "community", "ranking", "performance", "events"]);
  assert.deepEqual(after[3], before[0]);
  assert.equal(before[0].id, "performance");
  assert.equal(reorderPanel(before, "games", -1), before);
  assert.equal(reorderPanel(before, "games", 5), before);
});

const { defaultCollection, validateCollection, selectCollection } = await sourceModule("../src/components/collectionState.ts");
const collectionRooms = [
  { id: "alpha", title: "Álpha", playersOnline: 1, steamAppId: 1 },
  { id: "beta", title: "Beta", playersOnline: 2, steamAppId: 2 },
  { id: "gamma", title: "Gamma", playersOnline: 3, steamAppId: 3 },
];
test("collection search ignores accents and favorite filters do not mutate selection data", () => {
  const preferences = { ...defaultCollection(), favorites: ["beta"] };
  assert.deepEqual(selectCollection(collectionRooms, [], preferences, " alpha ", "all").map(r => r.id), ["alpha"]);
  assert.deepEqual(selectCollection(collectionRooms, [], preferences, "", "favorites").map(r => r.id), ["beta"]);
  assert.deepEqual(collectionRooms.map(r => r.id), ["alpha", "beta", "gamma"]);
});
test("developer order puts games without developer last and name order is deterministic", () => {
  const rooms = [{ ...collectionRooms[0], developer: "Toaplan" }, { ...collectionRooms[1] }, { ...collectionRooms[2], developer: "Cave" }];
  assert.deepEqual(selectCollection(rooms, [], { ...defaultCollection(), sort: "developer" }, "", "all").map(r => r.id), ["gamma", "alpha", "beta"]);
  const runs = [{ gameId: "beta", startedAt: 200 }, { gameId: "alpha", startedAt: 100 }];
  assert.deepEqual(selectCollection(collectionRooms, runs, defaultCollection(), "", "recorded").map(r => r.id), ["alpha", "beta"]);
  assert.deepEqual(selectCollection(collectionRooms, [], {...defaultCollection(), descending: true}, "", "all").map(r => r.id), ["gamma", "beta", "alpha"]);
});
test("saved collection preferences reject malformed values and deduplicate favorite ids", () => {
  assert.deepEqual(validateCollection(null), defaultCollection());
  assert.deepEqual(validateCollection({view:"invalid",sort:"invalid",descending:"yes",favorites:["beta",7,null,"beta",""]}), {...defaultCollection(),favorites:["beta"]});
});

const { defaultPreferences, validatePreferences } = await sourceModule("../src/components/settingsState.ts");
test("interface preferences migrate existing theme and density without inventing a startup mode", () => {
  assert.deepEqual(validatePreferences({appearance:"dark",compact:true}), {appearance:"dark",compact:true,startup:"collection",startupBigPicture:false,language:"pt-BR"});
  assert.deepEqual(validatePreferences({appearance:"light",compact:false,startup:"collection",startupBigPicture:true,language:"pt-BR"}), {appearance:"light",compact:false,startup:"collection",startupBigPicture:true,language:"pt-BR"});
});
test("invalid startup, theme and boolean settings fall back to safe defaults", () => {
  assert.deepEqual(validatePreferences({appearance:"unknown",compact:"yes",startup:"profile",startupBigPicture:"true"}), defaultPreferences());
  assert.deepEqual(validatePreferences(null), defaultPreferences());
});

const { translate, ENGLISH } = await sourceModule("../src/i18nMessages.ts");
test("language switching preserves source data and interpolates names as plain text", () => {
  assert.equal(translate("en", "Coleção"), "Collection");
  assert.equal(translate("pt-BR", "Coleção"), "Coleção");
  assert.equal(translate("en", " de "), " of ");
  assert.equal(translate("en", "Selecionar {game}", {game:"DoDonPachi"}), "Select DoDonPachi");
  assert.equal(translate("en", "Perfil de {name}", {name:"<Piloto>"}), "Profile for <Piloto>");
  assert.equal(translate("en", "Mushihimesama"), "Mushihimesama");
});
test("saved language preferences are validated and older preferences retain Portuguese", () => {
  assert.equal(validatePreferences({language:"en"}).language,"en");
  assert.equal(validatePreferences({language:"unknown"}).language,"pt-BR");
  assert.equal(validatePreferences({appearance:"dark"}).language,"pt-BR");
});
test("all static translation references have an English entry", async () => {
  const files = [new URL("../src/App.tsx", import.meta.url), ...(await (await import("node:fs/promises")).readdir(new URL("../src/components", import.meta.url))).filter(name=>name.endsWith(".tsx")).map(name=>new URL(`../src/components/${name}`,import.meta.url))];
  const missing=new Set();
  for(const file of files){
    const ast=ts.createSourceFile(file.pathname,await readFile(file,"utf8"),ts.ScriptTarget.Latest,true,ts.ScriptKind.TSX);
    function visit(node){if(ts.isCallExpression(node)&&node.expression.getText(ast)==="t"&&node.arguments[0]&&ts.isStringLiteral(node.arguments[0])){const key=node.arguments[0].text.trim();if(/[a-zA-ZÀ-ÿ]/.test(key)&&!Object.hasOwn(ENGLISH,key))missing.add(key);}ts.forEachChild(node,visit);}
    visit(ast);
  }
  assert.deepEqual([...missing],[]);
});

const { validateMapping, mappedPad, bindingIdentity } = await sourceModule("../src/components/controllerMappings.ts");
const controllerProfile = {deviceId:"Arcade test",bindings:{up:{kind:"axis",index:1,direction:-1},down:{kind:"axis",index:1,direction:1},left:{kind:"axis",index:0,direction:-1},right:{kind:"axis",index:0,direction:1},confirm:{kind:"button",index:2},back:{kind:"button",index:3}}};
test("controller profiles require all six unique inputs and bounded indexes",()=>{
  assert.deepEqual(validateMapping(controllerProfile),controllerProfile);
  assert.equal(validateMapping({...controllerProfile,bindings:{...controllerProfile.bindings,back:{kind:"button",index:2}}}),null);
  assert.equal(validateMapping({...controllerProfile,bindings:{...controllerProfile.bindings,up:{kind:"axis",index:1,direction:0}}}),null);
  assert.equal(validateMapping({...controllerProfile,bindings:{...controllerProfile.bindings,back:{kind:"button",index:128}}}),null);
  assert.equal(validateMapping({deviceId:"Arcade",bindings:{}}),null);
  assert.notEqual(bindingIdentity(controllerProfile.bindings.up),bindingIdentity(controllerProfile.bindings.down));
});
test("custom axes and buttons feed navigation without assuming a standard gamepad layout",()=>{
  const raw={buttons:Array.from({length:8},(_,index)=>({pressed:index===2})),axes:[0,-0.9]};
  const mapped=mappedPad(raw,controllerProfile);
  assert.equal(mapped.buttons[0].pressed,true);
  assert.equal(mapped.buttons[12].pressed,true);
  assert.equal(mapped.buttons[13].pressed,false);
  assert.equal(mapped.buttons[1].pressed,false);
  assert.deepEqual(mapped.axes,[0,0]);
  const input=new GamepadNavigationInput();
  assert.equal(input.read(mapped,0),null);
  input.read(mappedPad({buttons:[],axes:[0,0]},controllerProfile),1);
  assert.equal(input.read(mapped,2),"confirm");
});

const { applyRunAnalysis } = await sourceModule("../src/types/submission.ts");
test("analysis events identify the captured run and preserve the capture end time", () => {
  const runs = [
    { id: "old", nativePid: 10, gameId: "earthion", startedAt: 0, status: "analyzing", endedAt: 20 },
    { id: "new", nativePid: 11, gameId: "earthion", startedAt: 21, status: "recording" },
  ];
  const result = applyRunAnalysis(runs, { pid: 10, jogo_id: "earthion", status: "failed", message: "HUD" }, 30);
  assert.equal(result[0].status, "failed");
  assert.equal(result[0].endedAt, 20);
  assert.equal(result[0].message, "HUD");
  assert.strictEqual(result[1], runs[1]);
  assert.deepEqual(applyRunAnalysis(result, { pid: 10, jogo_id: "earthion", status: "analyzing" }, 40), result);
  assert.deepEqual(applyRunAnalysis(runs, { pid: 11, jogo_id: "other", status: "submitted" }, 40), runs);
});
test("recording is not marked submitted until native submission confirmation", () => {
  const runs = [{ id: "run", nativePid: 10, gameId: "earthion", startedAt: 0, status: "recording" }];
  const analyzing = applyRunAnalysis(runs, { pid: 10, jogo_id: "earthion", status: "analyzing" }, 20);
  assert.equal(analyzing[0].status, "analyzing");
  assert.equal(analyzing[0].endedAt, 20);
  const submitted = applyRunAnalysis(analyzing, { pid: 10, jogo_id: "earthion", status: "submitted" }, 50);
  assert.equal(submitted[0].status, "submitted");
  assert.equal(submitted[0].endedAt, 20);
});
const { mergePendingRuns } = await sourceModule("../src/types/submission.ts");
test("runs não enviadas voltam do disco e podem ser analisadas de novo ou descartadas", () => {
  const pending = [{ run_id: "r1", jogo_id: "earthion", iniciada_em: 100, encerrada_em: 450, erro: "game over" }];
  const runs = mergePendingRuns([], pending);
  assert.equal(runs.length, 1);
  assert.equal(runs[0].status, "failed");
  assert.equal(runs[0].runId, "r1");
  assert.equal(mergePendingRuns(runs, pending), runs, "a mesma run não entra duas vezes");
  const again = applyRunAnalysis(runs, { pid: 0, jogo_id: "earthion", run_id: "r1", status: "analyzing" }, 500);
  assert.equal(again[0].status, "analyzing");
  assert.equal(again[0].endedAt, 450);
  const sent = applyRunAnalysis(again, { pid: 0, jogo_id: "earthion", run_id: "r1", status: "submitted", score: 918200 }, 600);
  assert.equal(sent[0].status, "submitted");
  assert.equal(sent[0].score, 918200);
  assert.deepEqual(applyRunAnalysis(runs, { pid: 0, jogo_id: "earthion", run_id: "r1", status: "discarded" }, 700), []);
});

const { answer: robotxAnswer, robotxFromGame } = await sourceModule("../src/data/robotx.ts");
test("RobotX responde pela pergunta curada mais parecida e admite quando não sabe", () => {
  const items = [
    { question: "Quais são os controles?", answer: "Z atira, X bomba." },
    { question: "Qual a nave mais rápida?", answer: "A Type-B é a mais rápida." },
    { question: "Como vencer o chefão da fase 3?", answer: "Fique embaixo e mire no núcleo." },
  ];
  assert.equal(robotxAnswer("@RobotX Oi qual a nave mais rápida desse jogo?", items).text, "A Type-B é a mais rápida.");
  assert.equal(robotxAnswer("@robotx controles", items).text, "Z atira, X bomba.");
  assert.equal(robotxAnswer("como passo do chefao da fase 3", items).text, "Fique embaixo e mire no núcleo.");
  const unknown = robotxAnswer("@RobotX qual a previsão do tempo amanhã?", items);
  assert.equal(unknown.matched, undefined);
  assert.match(unknown.text, /Ainda não sei/);
  assert.deepEqual(robotxFromGame([{ q: "a", a: "b" }, { q: "" }, "x"]), [{ question: "a", answer: "b" }]);
});

const { moveTab } = await sourceModule("../src/components/tabOrder.ts");
test("abas reordenam ao arrastar", () => {
  assert.deepEqual(moveTab(["a", "b", "c"], "a", 2), ["b", "c", "a"]);
  assert.deepEqual(moveTab(["a", "b", "c"], "c", 0), ["c", "a", "b"]);
  assert.deepEqual(moveTab(["a", "b", "c"], "b", -1), ["b", "a", "c"]);
  assert.deepEqual(moveTab(["a", "b", "c"], "b", 9), ["a", "c", "b"]);
});

const { censor } = await sourceModule("../src/data/profanity.ts");
test("chat profanity filter masks pt/en/ja bad words without false positives", () => {
  assert.equal(censor("vai tomar no cu, porra!").text, "vai tomar no **, *****!");
  assert.equal(censor("PORRAAAA que jogo").text, "******** que jogo");
  assert.equal(censor("que f0da, filho da PUTA").text, "que ****, filho da ****");
  assert.equal(censor("Caralho, é FODA demais").text, "*******, é **** demais");
  assert.equal(censor("what the fuck, you motherfucker").text, "what the ****, you ************");
  assert.equal(censor("sh1t happens, @sshole").text, "**** happens, *******");
  assert.equal(censor("お前は死ねクソ野郎").text, "お前は＊＊＊＊野郎");
  assert.equal(censor("Ganhei!").changed, false);
  // Palavras comuns que contêm um termo continuam intactas.
  for (const text of ["vou assistir o cockpit no curso", "as naves e a casa", "retardar o chefe", "que desgraça de fase",
    "pass the class", "Scunthorpe", "楽しいしね、約束だよ", "やくそく", "カスタム"]) {
    assert.deepEqual(censor(text), { text, changed: false }, text);
  }
});
test("ROM do emulador: só pelo id do jogo no roms.json, sem nome de ROM no código", () => {
  assert.deepEqual(romsFor({ id: "aero-fighters-2" }), []);
  setRomList({ "aero-fighters-2": { rom: "sonicwi2" }, neogeo: { rom: "neogeo" }, axelay: { rom: "axelayu", sistema: "snes" }, ruim: "x" });
  assert.deepEqual(romsFor({ id: "aero-fighters-2", title: "Aero Fighters 2" }), ["sonicwi2"]);
  assert.equal(systemFor({ id: "aero-fighters-2" }), null);
  assert.deepEqual(romsFor({ id: "axelay" }), ["axelayu"]);
  assert.equal(systemFor({ id: "axelay" }), "snes");
  assert.deepEqual(romsFor({ id: "ruim" }), []);
  assert.deepEqual(romsFor({ id: "r-type", title: "R-Type" }), []);
  assert.deepEqual(romsFor({ id: "sonicwi2", title: "Aero Fighters 2" }), []);
});

const { emojify, emojifyTyping, emojiSuggestions, applySuggestion } = await sourceModule("../src/data/emoji.ts");
const { linkParts } = await sourceModule("../src/data/chatLinks.ts");

test("chat emoji shortcuts: :nome:, emoticons and suggestions", () => {
  assert.equal(emojify("gg :fogo: :desconhecido:"), "gg 🔥 :desconhecido:");
  assert.equal(emojify(":) boa <3 xD"), "🙂 boa ❤️ 😆");
  // Emoticon só como palavra inteira: links e horários ficam como estão.
  assert.equal(emojify("https://a.com/:) 10:30 aaa:)"), "https://a.com/:) 10:30 aaa:)");
  assert.equal(emojifyTyping("oi :) "), "oi 🙂 ");
  // O emoticon aparece no campo assim que é digitado; :p e :o esperam o espaço (:pizza:, :ok:).
  assert.equal(emojifyTyping("oi :)"), "oi 🙂");
  assert.equal(emojifyTyping("<3"), "❤️");
  assert.equal(emojifyTyping("vai :p"), "vai :p");
  assert.equal(emojifyTyping("vai :p "), "vai 😛 ");
  assert.equal(emojifyTyping("aaa:)"), "aaa:)");
  assert.equal(emojifyTyping("vai :gg:"), "vai 🏆");
  const s = emojiSuggestions("que :fo");
  assert.equal(s.query, "fo");
  assert.equal(s.items[0].emoji, "🔥");
  assert.equal(applySuggestion("que :fo", s.query, s.items[0].emoji), "que 🔥 ");
  assert.equal(emojiSuggestions("10:30"), null);
});

test("chat links become clickable parts", () => {
  assert.deepEqual(linkParts("entra aqui https://meet.google.com/chh-hdoi-uct."), [
    { text: "entra aqui " },
    { text: "https://meet.google.com/chh-hdoi-uct", url: "https://meet.google.com/chh-hdoi-uct" },
    { text: "." },
  ]);
  assert.deepEqual(linkParts("(veja www.shmupx.com)"), [{ text: "(veja " }, { text: "www.shmupx.com", url: "https://www.shmupx.com" }, { text: ")" }]);
  assert.deepEqual(linkParts("sem link"), [{ text: "sem link" }]);
});

const { podiumPlaces, samePodium, applyRunHighlight } = await sourceModule("../src/types/submission.ts");
test("room podium only changes when the top 3 order changes", () => {
  const before = podiumPlaces([{ posicao: 1, jogador_id: "ana" }, { posicao: 2, jogador_id: "bia" }, { posicao: 3, jogador_id: "caio" }]);
  const same = podiumPlaces([{ posicao: 1, jogador_id: "ana" }, { posicao: 2, jogador_id: "bia" }, { posicao: 3, jogador_id: "caio" }, { posicao: 4, jogador_id: "davi" }]);
  const swapped = podiumPlaces([{ posicao: 1, jogador_id: "bia" }, { posicao: 2, jogador_id: "ana" }, { posicao: 3, jogador_id: "caio" }]);
  assert.equal(same.has("davi"), false);
  assert.equal(samePodium(before, same), true);
  assert.equal(samePodium(before, swapped), false);
});
test("highlight progress attaches to the submitted run", () => {
  const runs = [{ id: "a", gameId: "aero", startedAt: 1, runId: "r1", status: "submitted" }, { id: "b", gameId: "aero", startedAt: 2, runId: "r2", status: "submitted" }];
  const result = applyRunHighlight(runs, { jogo_id: "aero", run_id: "r1", posicao: 2, status: "uploading", progresso: 0.5 });
  assert.deepEqual(result[0].highlight, { position: 2, status: "uploading", progress: 0.5, videoUrl: undefined });
  assert.equal(result[1].highlight, undefined);
});

const estadoLocal = await sourceModule("../src/data/estadoLocal.ts");

test("saved screen belongs to its account and odd fields fall back to defaults", () => {
  const raw = JSON.stringify({ uid: "u1", section: "ranking", activeRoomId: "ket", rankingRoomIds: ["ket", 3], settingsOpen: "yes", collection: { query: "ket", platform: 7 } });
  assert.equal(estadoLocal.parseScreen(raw, "u2"), null);
  const screen = estadoLocal.parseScreen(raw, "u1");
  assert.equal(screen.section, "ranking");
  assert.equal(screen.activeRoomId, "ket");
  assert.deepEqual(screen.rankingRoomIds, ["ket"]);
  assert.equal(screen.settingsOpen, false);
  assert.deepEqual(screen.collection, { query: "ket", platform: "all", library: "all" });
  assert.equal(estadoLocal.parseScreen("{broken", "u1"), null);
});
test("saved runs survive; unfinished ones come back interrupted only after the program closed", () => {
  const runs = [
    { id: "a", gameId: "ket", startedAt: 1, status: "analyzing", runId: "r1" },
    { id: "b", gameId: "ket", startedAt: 2, status: "submitted", score: 10 },
    { id: "c", gameId: 4, startedAt: 3, status: "submitted" },
  ];
  const reload = estadoLocal.parseRuns(JSON.stringify(runs), false);
  assert.deepEqual(reload.map((run) => [run.id, run.status]), [["a", "analyzing"], ["b", "submitted"]]);
  const restart = estadoLocal.parseRuns(JSON.stringify(runs), true);
  assert.equal(restart[0].status, "failed");
  assert.equal(restart[0].interrupted, true);
  assert.equal(restart[1].score, 10);
  // A mesma run guardada no disco como "Não enviada" (dá para analisar de novo) vale no lugar da interrompida.
  const merged = mergePendingRuns(restart, [{ run_id: "r1", jogo_id: "ket", iniciada_em: 1, encerrada_em: 5, erro: "Não enviada" }]);
  assert.deepEqual(merged.map((run) => run.id), ["b", "pending-r1"]);
});

test("progress cell joins loop and stage, and ALL replaces the stage once cleared", async () => {
  const { formatRunProgress } = await sourceModule("../src/data/runProgress.ts");
  const format = (run) => formatRunProgress(run, (stage) => `Stage ${stage}`);
  assert.equal(format({ loop: 1, cleared: true }), "1-ALL");
  assert.equal(format({ loop: 1, cleared: true, stage: 2 }), "1-2");
  assert.equal(format({ loop: 2, stage: 4 }), "2-4");
  assert.equal(format({ loop: 1, stage: 5 }), "1-5");
  assert.equal(format({ stage: 3 }), "Stage 3");
  assert.equal(format({ cleared: true }), "ALL");
  assert.equal(format({ loop: 2 }), null);
  assert.equal(format({}), null);
});

const recovery = await sourceModule("../src/auth/loginRecovery.ts");
function memoryStorage() {
  const items = new Map();
  return { getItem: (key) => items.get(key) ?? null, setItem: (key, value) => items.set(key, String(value)), removeItem: (key) => items.delete(key) };
}
function freshStorage() {
  Object.defineProperty(globalThis, "localStorage", { value: memoryStorage(), configurable: true, writable: true });
  Object.defineProperty(globalThis, "sessionStorage", { value: memoryStorage(), configurable: true, writable: true });
}

test("a step that never settles is rejected, a settled one passes through", async () => {
  await assert.rejects(recovery.withDeadline(new Promise(() => {}), 5, "sign-in"), (error) => error instanceof recovery.AuthStallError && error.step === "sign-in");
  assert.equal(await recovery.withDeadline(Promise.resolve(7), 50, "sign-in"), 7);
  await assert.rejects(recovery.withDeadline(Promise.reject(new Error("boom")), 50, "profile"), /boom/);
});
test("a stuck sign-in switches to safe storage at once and never loops", () => {
  freshStorage();
  assert.equal(recovery.usesSafeStorage(), false);
  assert.equal(recovery.prepareRecovery("sign-in", 1000), "reload-safe-storage");
  assert.equal(recovery.usesSafeStorage(), true);
  assert.equal(recovery.takeRecoveryNotice(), recovery.RECOVERED_MESSAGE);
  assert.equal(recovery.takeRecoveryNotice(), undefined);
  assert.equal(recovery.prepareRecovery("sign-in", 2000), "reload-safe-storage");
  assert.equal(recovery.prepareRecovery("sign-in", 3000), "give-up");
  assert.equal(recovery.prepareRecovery("sign-in", 3000 + 31 * 60_000), "reload-safe-storage");
});
test("a startup stall keeps the saved session on the first reload", () => {
  freshStorage();
  assert.equal(recovery.prepareRecovery("startup", 1000), "reload");
  assert.equal(recovery.usesSafeStorage(), false);
  assert.equal(recovery.prepareRecovery("startup", 2000), "reload-safe-storage");
  recovery.clearStalls();
  assert.equal(recovery.prepareRecovery("profile", 3000), "reload");
});
test("without storage to count stalls there is no reload", () => {
  freshStorage();
  globalThis.localStorage.setItem = () => { throw new Error("full"); };
  assert.equal(recovery.prepareRecovery("sign-in", 1000), "give-up");
});

const panel = await sourceModule("../src/data/playersPanelState.ts");
test("the saved player panel stays within limits and survives bad data", () => {
  assert.deepEqual(panel.parsePlayersPanel(null), { width: 336, closed: [] });
  assert.deepEqual(panel.parsePlayersPanel("{broken"), { width: 336, closed: [] });
  assert.deepEqual(panel.parsePlayersPanel('{"width":9999,"closed":["offline",3]}'), { width: 560, closed: ["offline"] });
  assert.equal(panel.clampPanelWidth(10), 260);
});

const lastOnline = await sourceModule("../src/data/lastOnline.ts");
test("last online reads like Steam", () => {
  const hour = 3_600_000, day = 24 * hour;
  const text = (ms) => lastOnline.lastOnlineParts(ms).map(({ count, unit }) => `${count} ${unit}`).join(" + ");
  assert.equal(text(0), "1 minute");
  assert.equal(text(17 * hour + 5000), "17 hour");
  assert.equal(text(day + 10 * hour), "1 day + 10 hour");
  assert.equal(text(4 * day), "4 day");
  assert.equal(text(15 * day), "2 week");
  assert.equal(text(250 * day), "8 month");
  assert.equal(text(3 * 365 * day + day), "3 year");
});
