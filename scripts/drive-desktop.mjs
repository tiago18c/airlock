// Drives the desktop app through browser sign requests, without a browser or
// the extension, and screenshots the request modal. The `wallets` scenario
// screenshots the Wallets screen and the Add wallet dialog instead: named
// alone, it opens the app-core tests' vault of the format before accounts,
// adds a kind and a sub-account to the account it becomes and a programmatic
// signer to one of its standalone offline keys, and shoots the whole list at
// the window's width and, copied into a frame, at a phone's (from its top,
// and from that offline key; the account also at 360 px, with the longest
// balance written into a copy, its sub-account's card and a key with no
// wallet, logging the card's height and the width of an address in a
// sub-account), then the end of the list. Then it opens an
// account's menu, its Export public keys, and reads another device's account
// on Add wallet, From another device (`share-*.png`). `add-wallet` shoots
// each form of the Add wallet dialog, at desktop and at phone width, and
// `vector-close` a Vector wallet's Settings and its Close this wallet
// section. `other-paths` adds an account of the public test phrase, then a
// wallet of the same words at a path of the person's own through Add
// wallet, and shoots the account's card with its Other paths card open and
// folded, at desktop and phone width, 400 and 360 px (`other-paths-*.png`). `sub-accounts`
// adds the same account, then sub-accounts through the dialog that names
// them, removes an empty one, and shows that one with a wallet is not
// removable (`sub-accounts-*.png`). `fee-refill` adds the same account's
// Ed25519 key and its programmatic signer, ticks "Refill the fees it pays"
// in the key's Settings and shoots them, at desktop and phone width; with
// DRIVE_RPC (a local validator that runs the signer program) it creates the
// signer's nonce account, sends from the signer, and shoots Review and Sign
// with the refill (`fee-refill-*.png`). See "Driving the desktop app" in
// AGENTS.md. `dialogs` opens the app's dialogs one after another, shoots
// them and checks how each takes the keyboard (`dialog-*.png`).
//
//   cargo build -p airlock -p bridge-host
//   node scripts/drive-desktop.mjs <outdir> [scenario...]
//
// Windows and Linux. On Windows the page is driven through WebView2's
// debugging port. On Linux it is driven through WebKitGTK's inspector server,
// and the app runs on a virtual display (Xvfb) when there is no DISPLAY, so a
// machine with no screen can run it; `xdotool` sizes the window. Each scenario
// writes <outdir>/<scenario>.png and prints the modal's buttons. With no
// scenario named, every sign request runs; `wallets` runs only when named. The app gets its own vault, webview profile
// and bridge pipe or socket, so an Airlock already running is left alone.
// DRIVE_PORT picks the debugging port (9555).
//
// `vector-close` adds a Vector wallet. On devnet
// its account was never created, so its Settings are shot as they are. With
// DRIVE_RPC set to a validator that runs the Vector program and its Ed25519
// verifier and gives airdrops (solana-test-validator with `--bpf-program`
// for each, from `node scripts/fetch-programs.mjs`), the app uses that RPC,
// creates the accounts, and shoots the section with SOL left, emptied, with
// Close opened, and once the close landed. Then it does the same for a
// Vector · Ed25519 wallet of an account of the public test phrase and a
// Vector · XMSS wallet of an account made from new words (asked before it
// is added, as every account's XMSS wallet is, and answered No, only this
// device; the public phrase's XMSS wallet is answered Yes, or not sure),
// emptied with Move everything out first, and fails unless the section says each is closed as
// Settings opens, in the same session (`vector-close-account-*.png`). Last,
// a Vector · ML-DSA-44 wallet of the account of the public test phrase:
// its creation shot on Review and Sign (`vector-mldsa44-review-create.png`),
// created, its Settings shot (`vector-mldsa44-created.png`, `-phone`), an
// airdrop to its address sent out of with Move everything out, shot on
// Review and Sign at its Verify (`vector-mldsa44-review-send.png`), and
// closed (`vector-close-account-mldsa44.png`). It fails unless the airdrop
// lands and the send its key signs does. The validator runs
// `vector_mldsa44.so` for it. Then a Vector · MAYO-2 wallet, whose account
// takes six transactions: two sent with Next step, its row and Settings
// shot part way (`vector-mayo2-row-partway.png`, `vector-mayo2-partway.png`).
// Then the wallet and its key are removed, and the key added again from the
// account's +, as on a device that never had them: its dialog and the + say
// the account is part way (`vector-mayo2-key-partway.png`,
// `vector-mayo2-plus-partway.png`), and the dialog after the wallet is
// added again offers Continue (`vector-mayo2-ask-partway.png`), which goes
// on with the third, named on Review and Sign as the first of the four
// that finish it
// (`vector-mayo2-review-continue.png`), to the last, Submit shot with Next
// step and as the last lands (`vector-mayo2-submit-next.png`,
// `vector-mayo2-submit-last.png`); then a send and a close as above. The
// validator runs `vector_mayo2.so` for it.
//
// `offered` adds a second wallet, Spare, and shoots Spare's Settings at a
// phone's width, the wallet picker opened, and a connect request sent through
// `bridge-host`: first with every wallet offered (`offered-*-before.png`),
// then with Offer in the wallet picker and to sites turned off for Spare
// (`offered-*-after.png`, and Wallets with its row's note), then for Main too, the wallet acting
// (`offered-*-none.png`). Each request is rejected, and both wallets are
// offered again after.
//
// `init-ask` adds an account of the public test phrase,
// then its EPS from the +, a Falcon-512 key and its Vector wallet from the
// key's line, an XMSS key and its Vector wallet from the dialog that asks
// (the question about other copies answered Yes, or not sure), a MAYO-2 key and its Vector wallet the same way, whose dialog says its six
// transactions and its rent, and Vector · Ed25519 from the +, and shoots each right after it is added:
// on a build with D30 the dialog that asks to set it up, at desktop width and
// at a phone's (`init-ask-*.png`, `init-ask-*-phone.png`). Each is answered
// Not now but the last, whose Initialize opens Review and Sign
// (`init-ask-review.png`), where nothing is signed. It only reads the
// cluster: nothing is funded.
//
// `xmss-restored` types in an account of the public test phrase, adds its
// XMSS wallet, shoots the question whether a copy of its words ever signed
// (`xmss-restored-ask.png`) and answers Yes, or not sure, so that it comes in
// restored, and shoots its Settings before its account exists
// (`xmss-restored-uninitialized.png`). With
// DRIVE_RPC (a validator that runs `vector.so`, `vector_ed25519.so` and
// `vector_xmss.so`), it initializes it, shoots its line and Settings, presses
// Rotate key with nothing scanned and shoots the rotation on Review and Sign,
// or the error a build that cannot rotate it there gives, and fails then.
// It sends the rotation, shoots the line and Settings once it landed (the
// line takes the next key once the node shows its own signature moved the
// account), and fails unless the wallet's key then signs a send that lands. Last it types
// in an account of PHRASE_2, answers No, only this device for its XMSS wallet, and shoots
// its line and Settings, which must not say restored (`xmss-restored-*.png`).
//
// `developer-idls` runs before the sign requests named with it. It shoots
// Settings, its top and its end (`developer-idls-settings.png`,
// `-settings-end.png`), and fails unless the Developer
// section is there exactly when AIRLOCK_DEVELOPER_SETTINGS, which the app
// takes from this script's own environment, turns it on. With DRIVE_RPC it
// makes that node the app's custom network and, when the section is there,
// chooses Devnet under IDLs from and shoots the section
// (`developer-idls-section.png`). The requests after it are then read on
// that network: with DRIVE_REVIEW=1 it fails unless Review and Sign has the
// borrowed-IDLs note exactly when an instruction is worded by devnet's.
//
// For before and after screenshots, build `main`, run this into one folder,
// then build the branch and run it into another. With DRIVE_REVIEW=1 each
// request is also opened on Review and Sign and shot as `<scenario>-review.png`.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import crypto from "node:crypto";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const out = process.argv[2];
if (!out) {
  console.error("usage: node scripts/drive-desktop.mjs <outdir> [scenario...]");
  process.exit(2);
}
const port = Number(process.env.DRIVE_PORT ?? 9555);
const windows = process.platform === "win32";
if (!windows && process.platform !== "linux") {
  console.error("drive-desktop.mjs runs on Windows and Linux");
  process.exit(2);
}
// The size of the page in every screenshot.
const VIEW = { width: 1200, height: 900 };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// DRIVE_TRACE=1 prints each message to and from the page's debugger.
const trace = (...args) => process.env.DRIVE_TRACE && console.error(...args);

// ---- keys and transactions ----

// A throwaway key, the same every run so screenshots match. Never fund it.
// DRIVE_SEED, 64 hex digits, is another key's seed: the fee payer of the
// transactions DRIVE_WIRES names, so the app holds the key that paid them.
const seed = process.env.DRIVE_SEED ? Buffer.from(process.env.DRIVE_SEED, "hex") : Buffer.alloc(32, 1);
if (seed.length !== 32) {
  console.error("DRIVE_SEED is the 64 hex digits of a 32-byte seed");
  process.exit(2);
}
const pkcs8 = Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), seed]);
const privateKey = crypto.createPrivateKey({ key: pkcs8, format: "der", type: "pkcs8" });
const payer = crypto.createPublicKey(privateKey).export({ format: "der", type: "spki" }).subarray(-32);

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const b58decode = (s) => {
  let n = 0n;
  for (const c of s) n = n * 58n + BigInt(B58.indexOf(c));
  const bytes = [];
  while (n > 0n) { bytes.unshift(Number(n & 255n)); n >>= 8n; }
  for (const c of s) { if (c !== "1") break; bytes.unshift(0); }
  return Buffer.from(bytes);
};
const b58encode = (buf) => {
  let n = BigInt("0x" + (Buffer.from(buf).toString("hex") || "0"));
  let s = "";
  while (n > 0n) { s = B58[Number(n % 58n)] + s; n /= 58n; }
  for (const b of buf) { if (b !== 0) break; s = "1" + s; }
  return s;
};

const recipient = b58decode("4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T");
const systemProgram = Buffer.alloc(32);
// A program no IDL on the device describes.
const unknownProgram = Buffer.alloc(32, 7);

/** A recent blockhash of `cluster`, so the modal counts down. Offline, a
 * zero one. */
const latestBlockhash = async (cluster) => {
  try {
    const res = await fetch(`https://api.${cluster}.solana.com`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getLatestBlockhash", params: [{ commitment: "finalized" }] }),
    });
    return b58decode((await res.json()).result.value.blockhash);
  } catch {
    console.log(`no ${cluster} blockhash, using a zero one`);
    return Buffer.alloc(32);
  }
};
let blockhash = await latestBlockhash("devnet");

const transferData = (lamports) => {
  const data = Buffer.alloc(12);
  data.writeUInt32LE(2, 0);
  data.writeBigUInt64LE(BigInt(lamports), 4);
  return data;
};

/** A length as the wire writes it: 7 bits a byte, low first. */
const shortVec = (n) => {
  const bytes = [];
  do {
    bytes.push((n & 0x7f) | (n > 0x7f ? 0x80 : 0));
    n >>= 7;
  } while (n > 0);
  return Buffer.from(bytes);
};

/** A legacy transaction paid and signed by `payer`, unsigned. `accounts`
 * follow the payer: writable ones, then `readonly` read-only ones at the end.
 * Each instruction is `[programIndex, accountIndexes, data]`. */
const legacy = (accounts, readonly, instructions, hash = blockhash) => {
  const keys = [payer, ...accounts];
  const compiled = instructions.map(([program, indexes, data]) =>
    Buffer.concat([Buffer.from([program, indexes.length, ...indexes]), shortVec(data.length), data]));
  const message = Buffer.concat([
    Buffer.from([1, 0, readonly, keys.length]), ...keys, hash,
    Buffer.from([instructions.length]), ...compiled,
  ]);
  return Buffer.concat([Buffer.from([1]), Buffer.alloc(64), message]);
};

/** The same as a v1 transaction (SIMD-0385), which holds up to 4,096 bytes
 * and sets no limits: the message, then the payer's empty signature. */
const v1 = (accounts, readonly, instructions, hash = blockhash) => {
  const keys = [payer, ...accounts];
  const headers = instructions.map(([program, indexes, data]) => {
    const header = Buffer.from([program, indexes.length, 0, 0]);
    header.writeUInt16LE(data.length, 2);
    return header;
  });
  const payloads = instructions.map(([, indexes, data]) => Buffer.concat([Buffer.from(indexes), data]));
  return Buffer.concat([
    Buffer.from([0x81, 1, 0, readonly]), Buffer.alloc(4), hash,
    Buffer.from([instructions.length, keys.length]), ...keys,
    ...headers, ...payloads, Buffer.alloc(64),
  ]);
};

/** A SOL transfer the app reads in words with the IDLs it ships. */
const transfer = (lamports) =>
  legacy([recipient, systemProgram], 1, [[2, [0, 1], transferData(lamports)]]);

/** A transfer whose data runs two bytes past what the System IDL describes. */
const longer = (lamports) =>
  legacy([recipient, systemProgram], 1, [
    [2, [0, 1], Buffer.concat([transferData(lamports), Buffer.from([0, 7])])],
  ]);

/** A transfer and an instruction of a program with no IDL on the device. */
const unread = (lamports) =>
  legacy([recipient, systemProgram, unknownProgram], 2, [
    [2, [0, 1], transferData(lamports)],
    [3, [0], Buffer.from([1, 2, 3])],
  ]);

/** A Realms `InsertTransaction` that adds a token transfer, which the
 * governance's treasury signs if the proposal passes, to a devnet proposal.
 * The payer adds it as the proposal owner. */
const realmsInsert = () => {
  const key = (s) => b58decode(s);
  const data = Buffer.from(
    "09000100000000000100000006ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9" +
    "040000000f3b53f07edb5d8db314d5bf2b85ef0c4b638456d6c8c8b7bb273e9ce4db6f2600019323c44b18fe" +
    "83e5279c6c93ef3cddc028a94b7981ce5c7c96d76d1d08d9afb2000037f663db6099732f62f62a024c412211" +
    "b8e1b38f453d51d1d8aac1115a64df8900015bc23274bb4904732133affcad237649e2ca951d63604c92ff8c" +
    "eae870bda45e01000a0000000c0010a5d4e800000006",
    "hex",
  );
  // payer, proposal, proposal transaction | governance, owner record, System, Rent, Realms
  return legacy([
    key("BYbRt5XhHoagQv7mnGdDsEGbVaC5eeM4oFQhr9P4KjYa"),
    key("6AFtFZvFKeBrRebJK8TRYxTaUwAaqcaMjuZSNzJ9XHz2"),
    key("UUqdy9qMnfEjgzMo5xsijZ2iZhLo66fnfkMyTUYKSFz"),
    key("BarM4bouviowiVdB71dHVLwwcknLPeJ7X6s3KtAu5myu"),
    systemProgram,
    key("SysvarRent111111111111111111111111111111111"),
    key("GovER5Lthms3bLBqWub97yVrMmEogzX7xNjdXpPPCVZw"),
  ], 5, [[7, [3, 1, 4, 0, 2, 0, 5, 6], data]]);
};

/** Publishing program-metadata's own IDL: allocate its `idl` metadata
 * account, initialize it, and make it immutable. */
const programMetadata = b58decode("ProgM6JCCvbYkfKqJYHePx4xxSUSqJp7rh8Lyv7nk7S");
const metadata = () => {
  const account = b58decode("9zzVPVwZojagC4mBCMrTi17Zu9KvXKoTvqnBL1vxYDyM");
  const programData = b58decode("F8hZ6cQFCNZ3UdNkhUfjgxxRnUD8HiYPobpk2qRVD7aB");
  const seed = Buffer.alloc(16);
  seed.write("idl");
  return legacy([account, programMetadata, programData, systemProgram], 3, [
    [2, [1, 0, 2, 3, 4], Buffer.concat([Buffer.from([7]), seed])],
    // utf8, zlib, json, direct, and the IDL in a later write
    [2, [1, 0, 2, 3, 2], Buffer.concat([Buffer.from([1]), seed, Buffer.from([1, 2, 1, 0])])],
    [2, [1, 0, 2, 3], Buffer.from([4])],
  ]);
};

/** A Raydium CP swap `initialize_v2` on devnet: the payer creates a pool of
 * wrapped SOL and another mint, with the creator fee on token 0 only. */
const cpPool = () => {
  const key = (s) => b58decode(s);
  const token = key("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
  const data = Buffer.alloc(8 + 8 * 3 + 2);
  Buffer.from("4399af27da102620", "hex").copy(data);
  data.writeBigUInt64LE(1_000_000_000n, 8); // 1 SOL in lamports
  data.writeBigUInt64LE(25_000_000n, 16);
  data.writeBigUInt64LE(0n, 24); // open now
  data.set([1, 1], 32); // Some(OnlyToken0)
  // payer | pool, LP mint, creator token 0, 1 and LP, vaults 0 and 1, fee
  // receiver, observation | AMM config, authority, mints 0 and 1, Token,
  // associated token, System, CP swap
  const accounts = [
    ...[11, 12, 13, 14, 15, 16, 17].map((n) => Buffer.alloc(32, n)),
    key("3oE58BKVt8KuYkGxx8zBojugnymWmBiyafWgMrnb6eYy"),
    Buffer.alloc(32, 18),
    Buffer.alloc(32, 19),
    Buffer.alloc(32, 20),
    key("So11111111111111111111111111111111111111112"),
    key("USDCoctVLVnvTXBEuP9s8hntucdJokbo17RwHuNXemT"),
    token,
    key("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"),
    systemProgram,
    key("DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb"),
  ];
  // creator, config, authority, pool, mint 0, mint 1, LP mint, creator 0, 1,
  // LP, vault 0, 1, fee receiver, observation, Token, token 0 and 1
  // programs, associated token, System
  const order = [0, 10, 11, 1, 12, 13, 2, 3, 4, 5, 6, 7, 8, 9, 14, 14, 14, 15, 16];
  return legacy(accounts, 8, [[17, order, data]]);
};

/** A Token-2022 `MintTo` of 123,456 tokens of a devnet mint with 6 decimals,
 * which the sentence reads from the mint account. The payer stands as the
 * mint authority. */
const mintTo = () => {
  const mint = b58decode("4VZURs67jSR9m8pkSP6Fj5SBoFnTGbbAcZPB5VTRiMRK");
  const token = b58decode("H3qxSLGUQa2DPEgPtgNswgrarfsUzVduCmGPotJB6xsy");
  const token2022 = b58decode("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
  const data = Buffer.alloc(9);
  data.writeUInt8(7, 0);
  data.writeBigUInt64LE(123_456_000_000n, 1);
  return legacy([mint, token, token2022], 1, [[3, [1, 2, 0], data]]);
};

/** A smart account's `executeTransactionSyncV2`: its vault sends 5 SOL, with
 * the payer signing as its one member. */
const syncV2 = () => {
  const settings = Buffer.alloc(32, 50);
  const vault = b58decode("4THLLkUU1txcreNwWi8sm81eVxNYUGQ9iX4NSCFRDd8z");
  const smartAccount = b58decode("SMRTzfY6DfH5ik3TKiyLFfXexV8uSG3d2UksSCYdunG");
  // One instruction. Its accounts are numbered after the member: the vault,
  // the recipient, the System program.
  const runs = Buffer.concat([Buffer.from([1, 2, 2, 0, 1, 12, 0]), transferData(5_000_000_000)]);
  // The tag, account 0, one signer, and a payload of instructions.
  const data = Buffer.concat([Buffer.from("5a51bb512746804e00010013000000", "hex"), runs]);
  return legacy([settings, vault, recipient, systemProgram, smartAccount], 2, [[5, [1, 5, 0, 2, 3, 4], data]]);
};

/** A token program `Batch`: a payment of 1 token, then the token account's
 * owner set to another key. */
const tokenBatch = () => {
  const mint = b58decode("4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU");
  const pay = Buffer.from([12, 0x40, 0x42, 0x0f, 0, 0, 0, 0, 0, 6]);
  const handOver = Buffer.concat([Buffer.from([6, 2, 1]), Buffer.alloc(32, 66)]);
  const data = Buffer.concat([
    Buffer.from([255, 4, pay.length]), pay, Buffer.from([2, handOver.length]), handOver,
  ]);
  const tokenProgram = b58decode("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
  return legacy([Buffer.alloc(32, 3), Buffer.alloc(32, 4), mint, tokenProgram], 2, [[4, [1, 3, 2, 0, 1, 0], data]]);
};

/** The first bytes of a Squads transaction, sent through a buffer. */
const squadsBuffer = () => {
  const squads = b58decode("SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf");
  // The tag, buffer 0, vault 0, a hash, 600 bytes in all, and four of them.
  const data = Buffer.concat([
    Buffer.from("f5c9716c253f1d590000", "hex"), Buffer.alloc(32, 7), Buffer.from("58020400000001010103", "hex"),
  ]);
  return legacy([Buffer.alloc(32, 60), Buffer.alloc(32, 50), systemProgram, squads], 3, [[4, [2, 1, 0, 0, 3], data]]);
};

/** The payer's own wallet given to a program, as an account to create. */
const prefund = () => {
  const data = Buffer.concat([Buffer.from([13, 0, 0, 0]), Buffer.alloc(16), Buffer.alloc(32, 66)]);
  return legacy([systemProgram], 1, [[1, [0], data]]);
};

/** A Jupiter `route_v2` on mainnet: the payer swaps 25 USDC for a quoted
 * 0.162 wrapped SOL in one Whirlpool step, accepting up to 0.5% less. The
 * amounts read the real mints' decimals from mainnet. */
const jupiterSwap = () => {
  const key = (s) => b58decode(s);
  const jupiter = key("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");
  const data = Buffer.alloc(8 + 8 * 2 + 2 * 3 + 4 + 6);
  Buffer.from("bb64facc31c4af14", "hex").copy(data);
  data.writeBigUInt64LE(25_000_000n, 8); // 25 USDC
  data.writeBigUInt64LE(162_000_000n, 16); // 0.162 SOL
  data.writeUInt16LE(50, 24); // slippage, in basis points
  data.writeUInt16LE(0, 26); // platform fee
  data.writeUInt16LE(0, 28); // positive slippage
  data.writeUInt32LE(1, 30); // one route step:
  data.set([17, 1], 34); // Whirlpool { a_to_b: true },
  data.writeUInt16LE(10_000, 36); // all of the input,
  data.set([0, 1], 38); // token 0 to token 1
  // payer | source and destination token accounts, pool | USDC, wrapped SOL,
  // Token, Jupiter, its event authority, Whirlpool
  const accounts = [
    Buffer.alloc(32, 21),
    Buffer.alloc(32, 22),
    Buffer.alloc(32, 23),
    key("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"),
    key("So11111111111111111111111111111111111111112"),
    key("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
    jupiter,
    key("D8cy77BBepLMngZx6ZukaTff5hCt1HrWyKk3Hnd9oitf"),
    key("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc"),
  ];
  // owner, source, destination, mints, token programs, no output account (the
  // program in its place), event authority, program | the step's accounts
  const order = [0, 1, 2, 4, 5, 6, 6, 7, 8, 7, 9, 3];
  return legacy(accounts, 6, [[7, order, data]], mainnetBlockhash);
};

/** The Ed25519 verifier's `Verify` and Vector's `Advance` for one Ed25519
 * account, not signed yet, which the payer relays: it expires after slot
 * 540,000,000. */
const vectorAdvance = () => {
  const vector = b58decode("CWSpjDVMTpnnxadpt99jxDML7zKN2CNP4fKpBNt4Rbug");
  const verifier = b58decode("24NFe1yqfouGJXoA9U5AwwCtDbfh5gpm71JfBVzsnibN");
  const instructionsSysvar = b58decode("Sysvar1nstructions1111111111111111111111111");
  const account = Buffer.alloc(32, 41);
  const message = Buffer.alloc(32, 42); // the address the key signs
  const verify = Buffer.alloc(64); // the signature alone
  // Advance and valid_until.
  const advance = Buffer.alloc(1 + 8);
  advance.writeUInt8(0, 0); // Advance
  advance.writeBigUInt64LE(540_000_000n, 1); // valid_until
  return legacy([account, message, instructionsSysvar, verifier, vector], 4, [
    [4, [1, 2], verify],
    [5, [1, 3], advance],
  ]);
};

/** The `Verify` and `Advance` of `vectorAdvance`, then a `Passthrough` that
 * runs a SOL transfer as the account's system PDA, the wallet's address. */
const vectorPassthrough = () => {
  const vector = b58decode("CWSpjDVMTpnnxadpt99jxDML7zKN2CNP4fKpBNt4Rbug");
  const verifier = b58decode("24NFe1yqfouGJXoA9U5AwwCtDbfh5gpm71JfBVzsnibN");
  const instructionsSysvar = b58decode("Sysvar1nstructions1111111111111111111111111");
  const account = Buffer.alloc(32, 41);
  // The system PDA of `account`: seeds [account] under the program.
  const wallet = b58decode("5LbG9Km1fNzoVCDziBnwZXZp9sV9Gsi51aysuCX1Qy5b");
  const message = Buffer.alloc(32, 42); // the address the key signs
  const verify = Buffer.alloc(64); // the signature alone
  // Advance and valid_until.
  const advance = Buffer.alloc(1 + 8);
  advance.writeUInt8(0, 0); // Advance
  advance.writeBigUInt64LE(540_000_000n, 1); // valid_until
  const inner = transferData(5_000_000);
  const length = Buffer.alloc(2);
  length.writeUInt16LE(inner.length);
  // Passthrough, one signer that signs as its system PDA, one instruction
  // with two accounts, one of which signs: the first (its index).
  const passthrough = Buffer.concat([Buffer.from([1, 1, 1, 1, 2, 1, 0]), length, inner]);
  // 1 account, 2 wallet, 3 recipient, 4 message, 5 sysvar, 6 verifier,
  // 7 program, 8 System
  return legacy(
    [account, wallet, recipient, message, instructionsSysvar, verifier, vector, systemProgram],
    5,
    [
      [6, [1, 4], verify],
      [7, [1, 5], advance],
      [7, [5, 1, 8, 2, 3], passthrough],
    ],
  );
};

// Vector's verifiers on devnet, with the bytes a `Verify` of each carries:
// the signature, and for XMSS its one state update first (count, offset,
// length, the next leaf).
const VERIFIERS = {
  ed25519: ["24NFe1yqfouGJXoA9U5AwwCtDbfh5gpm71JfBVzsnibN", 64],
  falcon512: ["9XQgDaPMvn4CES2eRPKBggufz9jX5UARYwCoB87dHDzH", 666],
  mldsa44: ["CV6eQx6vqekX8jtnojtiXKWDQJ6iCu5iFLeCpkQTzKG3", 2420],
  xmss: ["GhbFsGz7iUPY6zNfYFsJbhvwF2gNns5Un8PNv2KRGwav", 5 + 4 + 1037],
  mayo2: ["D6xQFYG6NXYwh5C3J7HfoQrezBbfe867PZivQHgPmGgW", 239],
};

/** The `Verify` of `scheme`'s verifier and Vector's `Advance` for one
 * account, not signed, then one instruction of the Vector program that the
 * account authorizes. `writable` and `readonly` are the accounts it names
 * beside the vector account; `instruction` gets where each is and returns
 * `[accountIndexes, data]`. An XMSS account's `Advance` never expires. */
const vectorAuthorizes = (scheme, writable, readonly, instruction) => {
  const [verifier, length] = VERIFIERS[scheme];
  const account = Buffer.alloc(32, 41);
  const message = Buffer.alloc(32, 42); // the address the key signs
  // Advance and valid_until.
  const advance = Buffer.alloc(1 + 8);
  advance.writeBigUInt64LE(scheme === "xmss" ? 0xffff_ffff_ffff_ffffn : 540_000_000n, 1);
  // 0 payer, 1 account, the writable ones | message, sysvar, verifier,
  // program, the read-only ones
  const at = 2 + writable.length;
  const [indexes, data] = instruction({
    payer: 0, account: 1, writable: (i) => 2 + i, readonly: (i) => at + 4 + i,
  });
  const verify = Buffer.alloc(length);
  // XMSS: one update of its 4-byte state, the leaf after leaf 6.
  if (scheme === "xmss") verify.set([1, 0, 0, 4, 0, 7, 0, 0, 0]);
  // v1, as the app builds them: an ML-DSA-44 signature alone is 2,420 bytes.
  return v1(
    [
      account, ...writable, message,
      b58decode("Sysvar1nstructions1111111111111111111111111"),
      b58decode(verifier),
      b58decode("CWSpjDVMTpnnxadpt99jxDML7zKN2CNP4fKpBNt4Rbug"),
      ...readonly,
    ],
    4 + readonly.length,
    [
      [at + 2, [1, at], verify],
      [at + 3, [1, at + 1], advance],
      [at + 3, indexes, data],
    ],
  );
};

/** Vector's `Initialize` of an Ed25519 account, which the payer pays for:
 * no account authorizes it. */
const vectorInitialize = () =>
  legacy(
    [
      Buffer.alloc(32, 41), systemProgram,
      b58decode(VERIFIERS.ed25519[0]),
      b58decode("CWSpjDVMTpnnxadpt99jxDML7zKN2CNP4fKpBNt4Rbug"),
    ],
    3,
    // Initialize, the state length (0 for Ed25519), the key.
    [[4, [0, 1, 2, 3], Buffer.concat([Buffer.from([2, 0, 0]), Buffer.alloc(32, 43)])]],
  );

/** A Falcon-512 account's `Withdraw` of 1.5 SOL to the recipient. */
const vectorWithdraw = () =>
  vectorAuthorizes("falcon512", [recipient], [], (at) => {
    const data = Buffer.alloc(9);
    data.writeUInt8(3, 0);
    data.writeBigUInt64LE(1_500_000_000n, 1);
    return [[at.account, at.writable(0)], data];
  });

/** An ML-DSA-44 account's `Close`, its balance to the recipient. */
const vectorClose = () =>
  vectorAuthorizes("mldsa44", [recipient], [], (at) =>
    [[at.account, at.writable(0)], Buffer.from([4])]);

/** An XMSS account's `InitializeNonce` of a nonce account. */
const vectorInitializeNonce = () =>
  vectorAuthorizes("xmss", [Buffer.alloc(32, 44)], [], (at) =>
    [[at.writable(0), at.account], Buffer.from([5])]);

/** A MAYO-2 account's `CloseNonce`, the nonce account's balance to the
 * recipient. */
const vectorCloseNonce = () =>
  vectorAuthorizes("mayo2", [Buffer.alloc(32, 44), recipient], [], (at) =>
    [[at.account, at.writable(0), at.writable(1)], Buffer.from([6])]);

/** An Ed25519 account's `Migrate` to a Falcon-512 key: its state length
 * (0) and the SHA-256 of the verifier and the key, which the key's first
 * `Initialize` gives the account. The account is its payer too, as the app
 * names it, then the System program. */
const vectorMigrate = () =>
  vectorAuthorizes("ed25519", [], [b58decode(VERIFIERS.falcon512[0]), systemProgram], (at) =>
    [[at.account, at.readonly(0), at.account, at.readonly(1)],
      Buffer.concat([Buffer.from([7, 0, 0]), Buffer.alloc(32, 45)])]);

/** A Subscriptions `createRecurringDelegation` as devnet executed one: the
 * payer lets an address pull up to 50,000,000 base units a week. */
const recurringDelegation = () => {
  const key = (s) => b58decode(s);
  const data = Buffer.from(
    "028ca99eb5a101000080f0fa0200000000803a0900000000000000000000000000c40fef6a0000000054fcf81e00000000",
    "hex",
  );
  // payer | delegation | subscription authority, delegatee, System, Subscriptions
  return legacy([
    key("5DGdiL13ddp6kjuSxFTFADBkEUucgHPvYyA49rQz4FYR"),
    key("54jTFFJa9f8HUYVopRq86ZTRTUnPgaBjKmk6JYERPgkR"),
    key("EyY6ZbS6Xq5cckMf1mc71fXQATF1m9HwiYgWDLBBaYg1"),
    systemProgram,
    key("De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44"),
  ], 4, [[5, [0, 2, 1, 3, 4], data]]);
};

// ---- scenarios: the transactions of one signTransaction request each ----

const scenarios = {
  transfer: () => [transfer(5)],
  unread: () => [unread(9)],
  batch: () => [transfer(5), unread(9)],
  longer: () => [longer(5)],
  maximum: () => [transfer(18446744073709551615n)],
  realms: () => [realmsInsert()],
  metadata: () => [metadata()],
  cpPool: () => [cpPool()],
  mintTo: () => [mintTo()],
  jupiter: () => [jupiterSwap()],
  vector: () => [vectorAdvance()],
  vectorPassthrough: () => [vectorPassthrough()],
  vectorInitialize: () => [vectorInitialize()],
  vectorWithdraw: () => [vectorWithdraw()],
  vectorClose: () => [vectorClose()],
  vectorInitializeNonce: () => [vectorInitializeNonce()],
  vectorCloseNonce: () => [vectorCloseNonce()],
  vectorMigrate: () => [vectorMigrate()],
  subscriptions: () => [recurringDelegation()],
  syncV2: () => [syncV2()],
  tokenBatch: () => [tokenBatch()],
  squadsBuffer: () => [squadsBuffer()],
  prefund: () => [prefund()],
};
// Scenarios on mainnet. The app is switched to it before each, and stays
// there for the rest of the run.
const onMainnet = new Set(["jupiter"]);
// DRIVE_WIRES names a JSON file of transactions as they are on the wire, an
// array of `{ name, wire }` with the wire in base64: each is one more
// scenario, on devnet. For transactions that landed, read back from a node.
if (process.env.DRIVE_WIRES) {
  for (const { name, wire } of JSON.parse(readFileSync(process.env.DRIVE_WIRES, "utf8"))) {
    scenarios[name] = () => [Buffer.from(wire, "base64")];
  }
}
let mainnetBlockhash = Buffer.alloc(32);
// Scenarios that send no request and drive a screen of the app. They run
// after the sign requests, and only when named.
const screens = new Set(["wallets", "add-wallet", "vector-close", "vector-migrate", "other-paths", "sub-accounts", "offered", "fee-refill", "init-ask", "xmss-restored", "rename", "dialogs", "typed-signer", "developer-idls"]);
const chosen = process.argv.slice(3);
for (const name of chosen) {
  if (!scenarios[name] && !screens.has(name)) {
    console.error(`unknown scenario ${name}; one of: ${[...Object.keys(scenarios), ...screens].join(", ")}`);
    process.exit(2);
  }
}
const signing = chosen.length ? chosen.filter((name) => scenarios[name]) : Object.keys(scenarios);
// The `wallets` scenario alone starts from the vault the app-core tests keep
// in the format before accounts (its password is in `old_files.rs`), which
// this build groups into an account on unlock. With sign requests it starts
// from a new vault, as they do.
const FIXTURE = join(root, "crates", "app-core", "tests", "fixtures");
const fromFixture = !signing.length && (chosen.includes("wallets") || chosen.includes("dialogs"));

// ---- app ----

const exe = (name) => join(root, "target", "debug", windows ? `${name}.exe` : name);
for (const name of ["airlock", "bridge-host"]) {
  if (!existsSync(exe(name))) {
    console.error(`${exe(name)} is missing: cargo build -p airlock -p bridge-host`);
    process.exit(1);
  }
}
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
if (fromFixture) {
  mkdirSync(join(out, "data"), { recursive: true });
  for (const name of ["vault.json", "workspace.json", "holdings.json"]) {
    writeFileSync(join(out, "data", name), readFileSync(join(FIXTURE, name)));
  }
}
// Linux, with no display: a virtual one, larger than the window.
let xvfb;
let display = process.env.DISPLAY;
if (!windows && !display) {
  display = await new Promise((resolve) => {
    xvfb = spawn("Xvfb", ["-displayfd", "3", "-screen", "0", "1600x3200x24", "-nolisten", "tcp"], {
      stdio: ["ignore", "ignore", "ignore", "pipe"],
    });
    xvfb.on("error", () => resolve(null));
    xvfb.stdio[3].once("data", (d) => resolve(`:${String(d).trim()}`));
  });
  if (!display) {
    console.error("no DISPLAY, and Xvfb did not start: sudo apt-get install xvfb");
    process.exit(1);
  }
}
// The bridge socket is `$XDG_RUNTIME_DIR/airlock/bridge.sock`, and a socket's
// path holds about a hundred bytes, so it gets a short folder of its own.
const runtime = windows ? null : mkdtempSync(join(tmpdir(), "airlock-drive-"));
const env = {
  ...process.env,
  // Set by `cargo run`. Without it dioxus takes the exe for a bundle and
  // looks for its assets, the IDL pack among them, beside it.
  CARGO_MANIFEST_DIR: join(root, "apps", "airlock"),
  AIRLOCK_DATA_DIR: join(out, "data"),
  ...(windows
    ? {
        LOCALAPPDATA: join(out, "local"),
        USERNAME: `drive-${port}`,
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      }
    : {
        DISPLAY: display,
        GDK_BACKEND: "x11",
        XDG_DATA_HOME: join(out, "local", "data"),
        XDG_CACHE_HOME: join(out, "local", "cache"),
        XDG_CONFIG_HOME: join(out, "local", "config"),
        XDG_RUNTIME_DIR: runtime,
        WEBKIT_INSPECTOR_HTTP_SERVER: `127.0.0.1:${port}`,
      }),
};
const app = spawn(exe("airlock"), [], { env, stdio: ["ignore", "ignore", "pipe"] });
app.stderr.on("data", (d) => writeFileSync(join(out, "app.log"), d, { flag: "a" }));
let host;
const stop = (code) => {
  host?.stdin.end();
  host?.kill();
  app.kill();
  xvfb?.kill();
  if (runtime) rmSync(runtime, { recursive: true, force: true });
  process.exit(code);
};
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => stop(1));

// Where the page's debugger listens: WebView2 lists its pages as JSON, and
// WebKitGTK's inspector server names the page's socket in the page it serves.
let socket;
for (let i = 0; i < 120 && !socket; i++) {
  await sleep(500);
  try {
    if (windows) {
      const pages = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      socket = pages.find((t) => t.type === "page")?.webSocketDebuggerUrl;
    } else {
      const path = (await (await fetch(`http://127.0.0.1:${port}/`)).text()).match(/\/socket\/\d+\/\d+\/WebPage/);
      if (path) socket = `ws://127.0.0.1:${port}${path[0]}`;
    }
  } catch {}
}
if (!socket) {
  console.error(`no page on port ${port}`);
  stop(1);
}
const ws = new WebSocket(socket);
await new Promise((r) => (ws.onopen = r));
// Without this a closed socket leaves every later message waiting for ever.
ws.onclose = (e) => {
  console.error(`the page's debugger closed its socket (${e.code})`);
  stop(1);
};
let nextId = 0;
const pending = new Map();
// WebKit's inspector speaks to the page through a target: a message for the
// page goes inside `Target.sendMessageToTarget`, and its answer comes back
// inside `Target.dispatchMessageFromTarget`.
let webkitPage;
ws.onmessage = (m) => {
  trace("<", String(m.data).slice(0, 300));
  let msg = JSON.parse(m.data);
  if (msg.method === "Target.targetCreated" && msg.params.targetInfo.type === "page") {
    webkitPage = msg.params.targetInfo.targetId;
    return;
  }
  if (msg.method === "Target.dispatchMessageFromTarget") msg = JSON.parse(msg.params.message);
  if (msg.id && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  }
};
const send = (method, params = {}) => new Promise((r) => {
  const id = ++nextId;
  pending.set(id, r);
  const message = JSON.stringify({ id, method, params });
  trace(">", message.slice(0, 200));
  ws.send(windows ? message : JSON.stringify({ id: ++nextId, method: "Target.sendMessageToTarget", params: { targetId: webkitPage, message } }));
});
if (!windows) {
  for (let i = 0; i < 40 && !webkitPage; i++) await sleep(250);
  if (!webkitPage) {
    console.error("the inspector named no page");
    stop(1);
  }
}
/** The value of `expression` in the page, awaited when it is a promise. */
const evaluate = async (expression) => {
  if (windows) {
    const res = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (res.result?.exceptionDetails) console.log("eval error:", JSON.stringify(res.result.exceptionDetails).slice(0, 400));
    return res.result?.result?.value;
  }
  // WebKit awaits in a call of its own.
  const made = await send("Runtime.evaluate", { expression: `(async () => (${expression}))()` });
  const res = await send("Runtime.awaitPromise", { promiseObjectId: made.result?.result?.objectId, returnByValue: true });
  if (made.result?.wasThrown || res.result?.wasThrown || res.error) {
    console.log("eval error:", JSON.stringify(res.error ?? res.result ?? made.result).slice(0, 400));
  }
  return res.result?.result?.value;
};
/** A PNG of the page, or of `clip` (`x`, `y`, `width`, `height`) in it. */
const capture = async (clip) => {
  if (windows) {
    const res = await send("Page.captureScreenshot", { format: "png", ...(clip ? { clip: { ...clip, scale: 1 } } : {}) });
    return Buffer.from(res.result.data, "base64");
  }
  const rect = clip ?? (await evaluate(`({ x: 0, y: 0, width: innerWidth, height: innerHeight })`));
  const res = await send("Page.snapshotRect", { ...rect, coordinateSystem: "Viewport" });
  return Buffer.from(res.result.dataURL.split(",")[1], "base64");
};
await send("Page.enable");
await send("Runtime.enable");
/** Size the page to `view` (`width`, `height`). */
const resize = async (view) => {
  if (windows) {
    await send("Emulation.setDeviceMetricsOverride", { ...view, deviceScaleFactor: 1, mobile: false });
    return;
  }
  // The window is sized from outside, twice: the second time by what the
  // first left the page short of, which is the window's own menu bar.
  const xdotool = (...args) => spawnSync("xdotool", args, { env, encoding: "utf8" });
  const id = xdotool("search", "--onlyvisible", "--name", "^Airlock$").stdout?.split("\n")[0];
  if (!id) {
    console.error("the window was not found, so it keeps its size: sudo apt-get install xdotool");
    return;
  }
  let { width, height } = view;
  for (let i = 0; i < 2; i++) {
    xdotool("windowsize", "--sync", id, String(width), String(height));
    await sleep(700);
    const page = await evaluate(`({ width: innerWidth, height: innerHeight })`);
    width += view.width - page.width;
    height += view.height - page.height;
  }
};
await resize(VIEW);
for (let i = 0; i < 60; i++) {
  await sleep(500);
  if (await evaluate(`!!document.querySelector('button')`)) break;
}
// On Windows a debug build started on its own does not load the stylesheets.
// On Linux it does, and a message this long gets no answer from the inspector.
if (windows) {
  const css = ["tokens.css", "main.css"]
    .map((f) => readFileSync(join(root, "crates", "app-ui-kit", "assets", f), "utf8"))
    .join("\n");
  await evaluate(`(() => { const s = document.createElement('style'); s.textContent = ${JSON.stringify(css)}; document.head.appendChild(s); return true; })()`);
}

// Run `body` in the page, with these helpers in scope.
const helpers = `
  const w = (ms) => new Promise((r) => setTimeout(r, ms));
  const visible = (el) => el && el.offsetParent !== null;
  const button = (text, root = document) => [...root.querySelectorAll('button')].find((b) => b.innerText.trim() === text && visible(b));
  const field = (text, root = document) => [...root.querySelectorAll('label')].find((l) => l.innerText.trim().startsWith(text));
  const modal = () => document.querySelector('.modal');
  const type = (el, value) => { const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, value); el.dispatchEvent(new Event('input', { bubbles: true })); };
  const until = async (f, ms = 15000) => { for (let t = 0; t < ms; t += 200) { const v = f(); if (v) return v; await w(200); } return null; };
  const buttons = () => [...document.querySelectorAll('button')].filter(visible).map((b) => b.innerText.trim()).join(' | ');
  // D30: once an account's EPS or Vector wallet is added, a dialog may ask to
  // set it up, after the chain is read: answer Not now. A build without it,
  // or a wallet already set up, waits \`ms\` for nothing.
  const notNowInit = async (ms = 20000) => {
    const ask = await until(() => document.querySelector('.modal.init-ask'), ms);
    if (!ask) return false;
    button('Not now', ask)?.click();
    await until(() => !document.querySelector('.modal.init-ask'));
    await w(300);
    return true;
  };
`;
const run = (body) => evaluate(`(async () => { ${helpers} ${body} })()`);

const wallet = await run(`
  for (const p of document.querySelectorAll('input[type=password]')) type(p, ${JSON.stringify(fromFixture ? "fixture-password" : "correct horse battery")});
  await w(200);
  (button('Create vault') ?? button('Unlock'))?.click();
  // A vault that has wallets opens elsewhere: go to Wallets.
  await until(() => !document.querySelector('input[type=password]'));
  if (!await until(() => button('Add wallet'), 3000)) {
    [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === 'Wallets')?.click();
  }
  if (!await until(() => button('Add wallet'))) return 'no Add wallet: ' + buttons();
  button('Add wallet').click();
  if (!await until(() => modal())) return 'no Add wallet dialog';
  await w(500);
  button('Private key', modal())?.click();
  if (!await until(() => field('Label', modal()))) return 'no Label field';
  await w(300);
  type(field('Label', modal()).querySelector('input'), 'Main');
  type(field('Private key', modal()).querySelector('textarea'), '${seed.toString("hex")}');
  await w(300);
  button('Save wallet', modal()).click();
  await w(1500);
  return document.body.innerText.includes('${b58encode(payer).slice(0, 4)}') ? 'ok' : 'not seen: ' + buttons();
`);
if (wallet !== "ok") {
  console.error(`wallet: ${wallet}`);
  stop(1);
}

/** Screenshot the window as it is. */
const shotPage = async (path) => writeFileSync(path, await capture());

// ---- wallets: the Wallets screen and the Add wallet dialog ----

// What the scenario reads on the Wallets screen and in Add wallet. The pull
// requests that change them change this table.
const WALLETS = {
  nav: "Wallets", // the sidebar's button, under `nav.nav`
  add: "Add wallet", // opens the dialog
  existing: "Existing wallet", // the dialog's tab
  seedKind: "Seed phrase", // the kind under it
  // Where a name changed, the newer is first, so the scenario also runs on a
  // build from before it.
  label: ["Account name", "Label"], // field
  phrase: ["Recovery phrase", "Seed phrase"], // field, a textarea
  derived: ".derive-list .derive-row input[type=checkbox]", // one per account
  save: ["Add account", "Add selected"],
  cancel: "Cancel",
  dialog: ".modal.add-wallet",
  // The list: an account's card, its header, a sub-account's card and its
  // header, and the + on a header that lists the kinds not added yet.
  account: ".seed-entry",
  accountHead: ".seed-head",
  sub: ".seed-sub",
  subHead: ".seed-sub-head",
  plus: "[aria-label^='Add a wallet to'], [aria-label^='Add a key or a wallet to']", // a header's +, by its accessible name
  kind: ".add-kind", // one kind not added, in the +'s menu
  kindName: ".add-kind-name",
  // A wallet's line on an account's card: a key's row's header, a line
  // inside it, or a line of its own. Before D27 each was an item of its own.
  row: ".compact-wallet, li.wallet-compact:not(:has(.compact-wallet))",
  rowKind: ".chip.kind", // its chip: what it is and its key's scheme (D32); before, the key's scheme, then its own
  keyInside: ".key-row-inside", // the lines of a key's row under its header
  fold: ".seed-fold", // a card's chevron, which collapses it
  noteTip: ".note-tip", // a note on a wallet, as an icon
  notSetUp: ["Not initialized on this cluster", "No nonce account yet", "Moved to another key", "Account cannot be used", "Part way created"], // the notes of a wallet that cannot act, by name: the Vector wallet's first
  noStep: ["Moved to another key", "Account cannot be used"], // those of them with no step to take: a Vector wallet whose account was moved on chain, or whose address holds what Initialize cannot make its account
  initialize: "Initialize", // a Vector wallet's step, in its Settings only
  createNonce: "Create nonce account", // a signer's step, in its Settings only
  signer: ["EPS · Ed25519", "EPS", "Signer"], // the kind added by the scenario, by its chip: the newest name first
  makeDefault: "Make default", // in a wallet's menu: its key's default
  menu: "More actions", // a row's three dots, by its accessible name
  addSub: "Add sub-account", // in an account's menu
  addSubConfirm: "Add", // in the dialog it opens
  nameSub: "Name", // in a sub-account's menu
  subName: "Payroll",
  nameSave: "Save",
  reading: "reading…", // a status still being read
  // A programmatic signer added with a standalone offline key of the
  // fixture as its authority, which the list shows under that key.
  programmatic: "Programmatic signer", // the kind, under Existing wallet
  authority: "Wallet", // the picker of the authority wallet
  authorityKey: "Offline 0",
  signerField: "Label", // the signer form's label field
  signerLabel: "Offline 0 signer",
  saveSigner: "Add programmatic signer",
  // Moving an account's keys to another device.
  exportKeys: "Export public keys", // in an account's and a sub-account's menu
  fromDevice: "From another device", // the kind under Existing wallet
  pasted: "Exported keys", // field, a textarea
  read: "Read",
  addAccount: "Add to this device",
  close: "Close",
  seedChip: "seed", // the header's filter, accounts only
  // A post-quantum key, added from the +: its row, and the dialog that asks
  // whether to add its Vector wallet.
  keyRow: ".key-row",
  ask: ".modal.vector-ask",
  notNow: "Not now",
  addVector: "Add Vector wallet",
  keyAlone: "ML-DSA-44", // answered Not now: the key and its wallet, no Vector wallet
  typedAsk: ".modal.typed-ask", // what the ML-DSA-44 key says before it is added
  typedAdd: "Add wallet", // its button
  keyWithVector: "Falcon-512", // answered Add Vector wallet
};
// The public test phrase. Never fund what it makes.
const PHRASE = "abandon ".repeat(23) + "art";
// A phone's width, for the second shot of the list. The desktop window
// is never narrower than 720px, so the list is copied into a frame this
// wide, with the page's own stylesheets, where the phone's rules apply.
const PHONE_WIDTH = 400;
// The narrowest phone a wallet's line is laid out for.
const PHONE_NARROW = 360;
// The longest balance a wallet's line is laid out for.
const LONGEST_BALANCE = "1,234.567890123 SOL";
// What a phone shot logs of its frame: the account card's height, the
// width an address has in a sub-account's row, and every wallet's first
// line that is more than one line high (it wrapped).
const MEASURE = `(doc) => {
  const card = doc.querySelector('.seed-entry');
  const sub = doc.querySelector('.seed-sub .compact-wallet:not(.key-line)');
  const addr = sub?.querySelector('.addr-full, .copy-addr');
  const top = (e) => Math.round(e.getBoundingClientRect().top);
  const height = (e) => e.getBoundingClientRect().height;
  // More than one row: taller than its tallest child.
  const tall = (e) => [...e.children].length > 1 && height(e) > Math.max(...[...e.children].map(height)) + 2;
  const name = (l) => l.closest('[aria-label]')?.getAttribute('aria-label');
  const lines = [...doc.querySelectorAll('.compact-line')];
  // A first line that wrapped: its balance and buttons on more than one
  // row, or not level with its chips.
  const wrapped = lines.filter((l) => {
    const tags = l.querySelector('.compact-tags'), end = l.querySelector('.compact-end');
    return end && (tall(end) || tall(end.querySelector('.wallet-side') ?? end) || (tags && Math.abs(top(tags) - top(end)) > 12));
  }).map(name);
  // Chips on more than one row, in their own column.
  const chipRows = lines.filter((l) => { const t = l.querySelector('.compact-tags'); return t && tall(t); }).map(name);
  return {
    card: card && Math.round(card.getBoundingClientRect().height),
    subAddress: addr && Math.round(addr.closest('.compact-line').getBoundingClientRect().width),
    wrapped,
    chipRows,
  };
}`;
// Another public test phrase, for words that are no account here yet.
const PHRASE_2 = "legal winner thank year wave sausage worth useful legal winner thank yellow";

const walletsScreen = async () => {
  const t = JSON.stringify(WALLETS);
  /** The page as tall as its content, up to 3000px, at `width`. */
  const tallFor = async (width) => {
    const height = await evaluate(`Math.min(3000, Math.max(900, document.querySelector('section.page')?.scrollHeight + 120 || 0))`);
    await resize({ width, height });
    await evaluate(`(() => { window.scrollTo(0, 0); document.querySelector('section.page')?.scrollTo?.(0, 0); document.querySelector('main')?.scrollTo?.(0, 0); return 1; })()`);
    await sleep(500);
  };
  const first = `const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);`;
  // Open Add wallet on Existing wallet, Seed phrase.
  const openSeedForm = `
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog: ' + buttons();
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no ' + t.phrase + ' field: ' + buttons();
  `;
  const added = await run(`
    const t = ${t};
    ${first}
    const nav = [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === t.nav);
    if (!nav) return 'no ' + t.nav + ' in ' + buttons();
    nav.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add + ': ' + buttons();
    // The fixture's seed wallets are of this phrase already.
    if (${fromFixture}) return 'ok';
    ${openSeedForm}
    type(first(t.label, dialog).querySelector('input'), 'Seed');
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    // The accounts it derives, the first one ticked: tick the second too.
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 2 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    if (!boxes[1].checked) boxes[1].click();
    await w(300);
    const addresses = [...dialog.querySelectorAll('.derive-row code')].map((c) => c.innerText.trim()).filter((s) => !s.startsWith('m/')).slice(0, 2);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1000);
    const seen = (a) => document.body.innerText.includes(a.slice(0, 4));
    return addresses.length === 2 && addresses.every(seen) ? 'ok' : 'not seen: ' + addresses.join(', ');
  `);
  if (added !== "ok") {
    console.error(`wallets: ${added}`);
    stop(1);
  }
  // With accounts on the list: add a kind, name a sub-account and add one.
  // A build without them lists the same wallets in its own way.
  const accounts = await run(`
    const t = ${t};
    // The account's row is drawn again as it changes: look it up each time.
    const account = () => document.querySelector(t.account);
    if (!account()) return 'no account on the list';
    const menu = (head) => head.querySelector('[aria-label="' + t.menu + '"]');
    const item = (text) => [...document.querySelectorAll('.pane-menu-list button, .more-item')].find((b) => b.innerText.trim() === text && visible(b));
    // The account's Signers, as rows of its cards.
    const signers = () => [...account().querySelectorAll(t.row)].filter((r) => [...r.querySelectorAll(t.rowKind)].some((c) => t.signer.includes(c.innerText.trim()))).length;
    const left = signers();
    // The first + whose menu offers a Signer: number 0's is added already
    // in the fixture, so it is a sub-account's.
    let added = false;
    for (const plus of [...account().querySelectorAll(t.plus)]) {
      plus.click();
      await w(300);
      const signer = [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => t.signer.includes(k.querySelector(t.kindName)?.innerText.trim()) && !k.disabled);
      if (signer) { signer.click(); added = true; break; }
      document.querySelector('.pane-menu-backdrop')?.click();
      await w(200);
    }
    if (!added) return 'no ' + t.signer[0] + ' to add';
    if (!await until(() => signers() > left, 30000)) return t.signer[0] + ' was not added: ' + (account().querySelector('.error')?.innerText ?? '');
    await notNowInit();
    // Sub-account 1 is named.
    const sub = () => account().querySelector(t.sub);
    if (!sub()) return 'no sub-account';
    menu(sub().querySelector(t.subHead)).click();
    await w(300);
    item(t.nameSub)?.click();
    const name = await until(() => modal()?.querySelector('input[type=text]'));
    if (!name) return 'no name dialog';
    // The field takes the current name as it opens: type after that.
    await w(500);
    type(name, t.subName);
    await w(200);
    button(t.nameSave, modal()).click();
    if (!await until(() => sub().querySelector(t.subHead).innerText.includes(t.subName))) return 'not named';
    // And one more sub-account.
    const before = account().querySelectorAll(t.sub).length;
    menu(account().querySelector(t.accountHead)).click();
    await w(300);
    item(t.addSub)?.click();
    // A build that asks for its name first: add it unnamed.
    const asked = await until(() => modal() && button(t.addSubConfirm, modal()), 3000);
    asked?.click();
    if (!await until(() => account().querySelectorAll(t.sub).length > before, 30000)) return 'no sub-account added: ' + (account().querySelector('.error')?.innerText ?? '');
    // What the chain has, read once per number.
    await until(() => !document.body.innerText.includes(t.reading), 180000);
    await w(500);
    return 'ok';
  `);
  console.log(`wallets: accounts: ${accounts}`);
  // A post-quantum key of the account's number 0, added from the +, and the
  // dialog that asks for its Vector wallet: answered Not now for one key
  // and Add Vector wallet for another.
  const addKey = (scheme, before = false) => run(`
    const t = ${t};
    const account = () => document.querySelector(t.account);
    const plus = account()?.querySelector(t.accountHead + ' ' + t.plus);
    if (!plus) return 'no + on the account';
    plus.scrollIntoView({ block: 'center' });
    plus.click();
    const item = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => k.querySelector(t.kindName)?.innerText.trim() === ${JSON.stringify(scheme)}));
    if (!item) { document.querySelector('.pane-menu-backdrop')?.click(); return 'no key ' + ${JSON.stringify(scheme)} + ' in the +'; }
    item.click();
    // A key that is a wallet too (ML-DSA-44) says so first, and is added
    // with it once that is answered.
    const first = await until(() => document.querySelector(t.ask) || document.querySelector(t.typedAsk), 60000);
    if (first?.matches(t.typedAsk)) {
      if (${JSON.stringify(!!before)}) { await w(600); return 'asked'; }
      button(t.typedAdd, first).click();
    }
    const ask = await until(() => document.querySelector(t.ask), 60000);
    if (!ask) return 'no dialog: ' + (account().querySelector('.error')?.innerText ?? buttons());
    // What the chain has there, once read.
    await until(() => !ask.innerText.includes('Reading what the chain'), 60000);
    await w(500);
    return 'ok';
  `);
  const answerKey = (answer) => run(`
    const t = ${t};
    const ask = document.querySelector(t.ask);
    if (!ask) return 'no dialog';
    const rows = () => document.querySelectorAll(t.account + ' ' + t.row).length;
    const had = rows();
    button(${JSON.stringify(answer === "add")} ? t.addVector : t.notNow, ask).click();
    if (!await until(() => !document.querySelector(t.ask))) return 'dialog stayed open';
    if (${JSON.stringify(answer === "add")} && !await until(() => rows() > had, 60000)) return 'no Vector wallet added: ' + (document.querySelector(t.account).querySelector('.error')?.innerText ?? '');
    if (${JSON.stringify(answer === "add")}) await notNowInit();
    await w(800);
    return 'ok';
  `);
  /** Scroll the account's first row that names `text` to the middle. */
  const showRow = (text) => evaluate(`(() => { const t = ${t}; const r = [...document.querySelectorAll(t.account + ' ' + t.row)].find((r) => r.innerText.includes(${JSON.stringify(text)}) || r.getAttribute('aria-label')?.includes(${JSON.stringify(text)})); r?.scrollIntoView({ block: 'center' }); return !!r; })()`);
  // The ML-DSA-44 key is a wallet too: the dialog that says so, answered
  // Add wallet, then the one that offers its Vector wallet.
  let alone = await addKey(WALLETS.keyAlone, true);
  if (alone === "asked") {
    await shotPage(join(out, "wallets-key-typed-ask.png"));
    alone = await run(`
      const t = ${t};
      button(t.typedAdd, document.querySelector(t.typedAsk)).click();
      const ask = await until(() => document.querySelector(t.ask), 60000);
      if (!ask) return 'no dialog: ' + (document.querySelector(t.account).querySelector('.error')?.innerText ?? buttons());
      await until(() => !ask.innerText.includes('Reading what the chain'), 60000);
      await w(500);
      return 'ok';
    `);
  }
  console.log(`wallets: key ${WALLETS.keyAlone}: ${alone}`);
  if (alone === "ok") {
    await shotPage(join(out, "wallets-key-ask.png"));
    console.log(`wallets: not now: ${await answerKey("not now")}`);
    await showRow(WALLETS.keyAlone);
    await sleep(300);
    await shotPage(join(out, "wallets-key-alone.png"));
  }
  const withVector = await addKey(WALLETS.keyWithVector);
  console.log(`wallets: key ${WALLETS.keyWithVector}: ${withVector}`);
  if (withVector === "ok") {
    console.log(`wallets: add Vector wallet: ${await answerKey("add")}`);
    await showRow(WALLETS.keyWithVector + " key");
    await sleep(300);
    await shotPage(join(out, "wallets-key-vector.png"));
    // Its Vector wallet's Details, where its key is shown by its hash.
    const details = await run(`
      const b = [...document.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Details of ') && b.getAttribute('aria-label').endsWith('Vector · ' + ${JSON.stringify(WALLETS.keyWithVector)}) && visible(b));
      if (!b) return 'no Details button';
      b.click();
      if (!await until(() => modal())) return 'no dialog';
      await w(800);
      return 'ok';
    `);
    console.log(`wallets: vector details: ${details}`);
    if (details === "ok") {
      await shotPage(join(out, "wallets-vector-details.png"));
      await run(`const m = modal(); button('Close', m)?.click(); await until(() => !modal()); return 1;`);
    }
  }
  // D27: the account's Vector · Ed25519 wallet, where Vector wallets are
  // offered, so its Ed25519 key's row holds its own wallet, its EPS and it.
  const edVector = await run(`
    const t = ${t};
    const account = () => document.querySelector(t.account);
    const plus = account()?.querySelector(t.accountHead + ' ' + t.plus);
    if (!plus) return 'no + on the account';
    plus.click();
    const item = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => k.querySelector(t.kindName)?.innerText.trim() === 'Vector · Ed25519'), 3000);
    if (!item || item.disabled) { document.querySelector('.pane-menu-backdrop')?.click(); await w(200); return 'not offered'; }
    const had = account().querySelectorAll(t.row).length;
    item.click();
    if (!await until(() => account().querySelectorAll(t.row).length > had, 60000)) return 'not added: ' + (account().querySelector('.error')?.innerText ?? '');
    await notNowInit();
    await w(800);
    return 'ok';
  `);
  console.log(`wallets: Vector · Ed25519: ${edVector}`);
  /** The account's card alone, at desktop width, into `name`. */
  const shotAccount = async (name) => {
    await tallFor(VIEW.width);
    const rect = await evaluate(`(() => { const r = document.querySelector(${JSON.stringify(WALLETS.account)})?.getBoundingClientRect(); return r && { x: Math.max(0, Math.floor(r.x) - 8), y: Math.max(0, Math.floor(r.y) - 8), width: Math.ceil(r.width) + 16, height: Math.ceil(r.height) + 16 }; })()`);
    if (rect) writeFileSync(join(out, name), await capture(rect));
    else console.error(`wallets: no ${name}`);
  };
  await shotAccount("wallets-rows.png");
  // The EPS inside number 0's Ed25519 row made that row's default, from its
  // menu: the menu open, then the card with the EPS on the row's header.
  const eps = await run(`
    const t = ${t};
    const account = () => document.querySelector(t.account);
    // Number 0's rows: those of the account's own list, not a sub-account's.
    const own = () => [...account().querySelectorAll(':scope > .seed-body > .key-row')];
    const line = own().flatMap((r) => [...r.querySelectorAll(t.keyInside + ' ' + t.row)]).find((r) => [...r.querySelectorAll(t.rowKind)].some((c) => t.signer.includes(c.innerText.trim())));
    if (!line) return 'no EPS inside a row';
    line.scrollIntoView({ block: 'center' });
    const more = line.querySelector('[aria-label="' + t.menu + '"]');
    if (!more) return 'no menu on the EPS line';
    more.click();
    const item = await until(() => [...document.querySelectorAll('.pane-menu-list button, .more-item')].find((b) => b.innerText.trim() === t.makeDefault && visible(b)), 3000);
    if (!item) return 'no ' + t.makeDefault + ' in: ' + [...document.querySelectorAll('.pane-menu-list button')].map((b) => b.innerText.trim()).join(' / ');
    await w(400);
    return 'ok ' + (item.getAttribute('title') ?? '');
  `);
  console.log(`wallets: EPS menu: ${eps}`);
  if (String(eps).startsWith("ok")) {
    await shotPage(join(out, "wallets-make-default.png"));
    const chosen = await run(`
      const t = ${t};
      const item = [...document.querySelectorAll('.pane-menu-list button, .more-item')].find((b) => b.innerText.trim() === t.makeDefault && visible(b));
      item.click();
      const account = () => document.querySelector(t.account);
      const head = () => account().querySelector(':scope > .seed-body > .key-row > .compact-wallet');
      if (!await until(() => [...(head()?.querySelectorAll(t.rowKind) ?? [])].some((c) => t.signer.includes(c.innerText.trim())), 10000)) return 'the row header is not the EPS: ' + head()?.innerText;
      await w(500);
      return 'ok';
    `);
    console.log(`wallets: EPS made default: ${chosen}`);
    if (chosen === "ok") await shotAccount("wallets-eps-default.png");
  } else {
    await run(`document.querySelector('.pane-menu-backdrop')?.click(); await w(200); return 1;`);
  }
  // A signer of a standalone key, from the fixture's vault only: a new
  // vault has no standalone key.
  if (fromFixture) {
    const signer = await run(`
      const t = ${t};
      button(t.add).click();
      const dialog = await until(() => document.querySelector(t.dialog));
      if (!dialog) return 'no dialog: ' + buttons();
      button(t.existing, dialog)?.click();
      await w(300);
      const kind = button(t.programmatic, dialog.querySelector('.segmented') ?? dialog);
      if (!kind) return 'no ' + t.programmatic + ' in: ' + [...dialog.querySelectorAll('.segmented button')].map((b) => b.innerText.trim()).join(' / ');
      kind.click();
      // Its own fields, once the form is the signer's.
      const picker = await until(() => field(t.authority, dialog)?.querySelector('.picker-button'));
      if (!picker) return 'no ' + t.authority + ' picker in: ' + [...dialog.querySelectorAll('label')].map((l) => l.innerText.trim().slice(0, 30)).join(' / ');
      const label = field(t.signerField, dialog)?.querySelector('input');
      if (!label) return 'no ' + t.signerField + ' field';
      type(label, t.signerLabel);
      picker.click();
      const key = await until(() => [...dialog.querySelectorAll('.picker-menu .picker-item')].find((b) => b.innerText.includes(t.authorityKey)));
      if (!key) return 'no ' + t.authorityKey + ' to choose';
      key.click();
      await w(300);
      button(t.saveSigner, dialog).click();
      if (!await until(() => !document.querySelector(t.dialog))) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
      await w(1000);
      return 'ok';
    `);
    console.log(`wallets: signer: ${signer}`);
  }
  const top = `(() => { window.scrollTo(0, 0); document.querySelector('section.page')?.scrollTo?.(0, 0); document.querySelector('main')?.scrollTo?.(0, 0); return 1; })()`;
  // The whole list in one shot: the page as tall as its content.
  const tall = async (width) => {
    const height = await evaluate(`Math.min(3000, Math.max(900, document.querySelector('section.page')?.scrollHeight + 120 || 0))`);
    await resize({ width, height });
    await evaluate(top);
    await sleep(500);
  };
  await tall(VIEW.width);
  await shotPage(join(out, "wallets.png"));
  // The list as it is now, in a frame as wide as a phone. With `from`, the
  // frame's list starts at the entry whose text has it: the shot is no
  // taller than the window, and a phone's list is taller than that.
  // `width` is the frame's (PHONE_WIDTH, or PHONE_NARROW); `crop` shoots
  // only the first element it matches whose text has `cropText`; `longest`
  // writes the longest balance the screen has into every wallet's line of
  // the copy first (it is a copy: nothing is funded), to show its first
  // line holds it. Each shot logs what `measure` says of the frame.
  const phoneShot = async (name, from, { width = PHONE_WIDTH, crop = null, cropText = null, longest = false } = {}) => {
    const frame = await run(`
      const page = document.querySelector('section.page');
      if (!page) return null;
      const head = [...document.querySelectorAll('link[rel=stylesheet], style')].map((e) => e.outerHTML).join('');
      const theme = document.documentElement.getAttribute('data-theme');
      const f = document.createElement('iframe');
      f.id = 'drive-phone';
      f.style.cssText = 'position:fixed;left:0;top:0;width:${width}px;height:3000px;border:0;z-index:99999;background:var(--bg)';
      document.body.appendChild(f);
      // Written into a blank frame, which shares the page's origin, so the
      // stylesheets load as they do for the page.
      const doc = await until(() => f.contentDocument, 5000);
      if (!doc) return null;
      doc.open();
      doc.write('<!doctype html><html' + (theme ? ' data-theme="' + theme + '"' : '') + '><head><meta name="viewport" content="width=device-width">' + head + '</head><body><div class="app"><main class="main">' + page.outerHTML + '</main></div></body></html>');
      doc.close();
      if (!await until(() => f.contentDocument?.querySelector('section.page'), 5000)) return null;
      const from = ${JSON.stringify(from ?? null)};
      if (from) {
        const items = [...f.contentDocument.querySelectorAll('.wallet-list > li')];
        const at = items.findIndex((li) => li.querySelector('h3, .address-title, .title')?.innerText.trim() === from || li.innerText.split('\\n')[0].trim() === from);
        if (at < 0) return null;
        items.forEach((li, i) => { if (i < at || i > at + 2) li.remove(); });
      }
      if (${longest}) {
        for (const end of f.contentDocument.querySelectorAll('.compact-end')) {
          let b = end.querySelector('.balance');
          if (!b && end.closest('.compact-wallet:not(.key-line)')) { b = f.contentDocument.createElement('span'); b.className = 'balance'; end.prepend(b); }
          if (b) b.textContent = ${JSON.stringify(LONGEST_BALANCE)};
        }
      }
      await w(1200);
      const h = Math.min(3000, f.contentDocument.querySelector('section.page').scrollHeight + 32);
      f.style.height = h + 'px';
      await w(300);
      const doc2 = f.contentDocument;
      const measured = (${MEASURE})(doc2);
      const crop = ${JSON.stringify(crop)}, cropText = ${JSON.stringify(cropText)};
      if (crop) {
        const el = [...doc2.querySelectorAll(crop)].find((e) => !cropText || e.innerText.includes(cropText) || e.getAttribute('aria-label')?.includes(cropText));
        if (!el) return null;
        el.scrollIntoView({ block: 'start' });
        await w(200);
        const r = el.getBoundingClientRect();
        return { x: Math.max(0, Math.floor(r.x) - 8), y: Math.max(0, Math.floor(r.y) - 8), width: Math.min(${width}, Math.ceil(r.width) + 16), height: Math.ceil(r.height) + 16, measured };
      }
      return { x: 0, y: 0, width: ${width}, height: h, measured };
    `);
    if (frame) {
      console.log(`wallets: ${name}: ${JSON.stringify(frame.measured)}`);
      delete frame.measured;
      writeFileSync(join(out, name), await capture(frame));
    } else console.error(`wallets: no ${name}`);
    await evaluate(`(() => { document.getElementById('drive-phone')?.remove(); return 1; })()`);
  };
  await phoneShot("wallets-phone.png");
  // The account alone at a phone's width.
  const accountName = await evaluate(`document.querySelector(${JSON.stringify(WALLETS.account)} + ' .seed-name')?.innerText.trim() ?? null`);
  if (accountName) {
    await phoneShot("wallets-rows-phone.png", accountName);
    await phoneShot("wallets-rows-phone-360.png", accountName, { width: PHONE_NARROW });
    // The longest first line the screen has, at the narrowest width.
    await phoneShot("wallets-rows-phone-longest-360.png", accountName, { width: PHONE_NARROW, longest: true });
    // A sub-account's card, and a post-quantum key's line with no wallet.
    await phoneShot("wallets-sub-phone.png", accountName, { crop: WALLETS.sub, cropText: WALLETS.subName });
    await phoneShot("wallets-sub-phone-360.png", accountName, { width: PHONE_NARROW, crop: WALLETS.sub, cropText: WALLETS.subName });
    await phoneShot("wallets-key-alone-phone-360.png", accountName, { width: PHONE_NARROW, crop: WALLETS.keyRow, cropText: WALLETS.keyAlone });
  }
  if (fromFixture) await phoneShot("wallets-phone-key.png", WALLETS.authorityKey);
  // The + of the account's first sub-account, open, after its status read.
  await resize(VIEW);
  await evaluate(top);
  const menu = await run(`
    const t = ${t};
    const plus = document.querySelector(t.account + ' ' + t.sub + ' ' + t.plus) ?? document.querySelector(t.plus);
    if (!plus) return 'no +';
    plus.scrollIntoView({ block: 'center' });
    plus.click();
    if (!await until(() => document.querySelector('.pane-menu-list ' + t.kind))) return 'no menu';
    await w(500);
    return 'ok';
  `);
  if (menu === "ok") await shotPage(join(out, "wallets-plus.png"));
  else console.error(`wallets: plus: ${menu}`);
  await run(`document.querySelector('.pane-menu-backdrop')?.click(); await w(200); return 1;`);
  // A note's tip, open as a tap opens it.
  const note = await run(`
    const t = ${t};
    const tip = document.querySelector(t.noteTip);
    if (!tip) return 'no note';
    tip.scrollIntoView({ block: 'center' });
    tip.focus();
    tip.click();
    await w(500);
    return tip.getAttribute('aria-label') + ': ' + document.getElementById(tip.getAttribute('aria-describedby'))?.innerText;
  `);
  console.log(`wallets: note: ${note}`);
  if (!String(note).startsWith("no ")) await shotPage(join(out, "wallets-note.png"));
  await run(`document.activeElement?.blur(); await w(200); return 1;`);
  // A wallet that cannot act yet, a signer with no nonce account or a Vector
  // wallet not initialized, says so one way (D34): its note, no balance, Send
  // disabled with the reason, and no step of its own on the list. The Vector
  // wallets say it once the chain was read.
  const unset = await run(`
    const t = ${t};
    const lines = () => [...document.querySelectorAll('.compact-wallet, .wallet-row:not(.wallet-compact) > .wallet-head')]
      .map((line) => [line, [...line.querySelectorAll(t.noteTip)].find((tip) => t.notSetUp.includes(tip.getAttribute('aria-label')))])
      .filter(([, tip]) => tip);
    await until(() => lines().some(([, tip]) => tip.getAttribute('aria-label') === t.notSetUp[0]), 20000);
    const found = lines();
    if (!found.length) return 'no wallet with a ' + t.notSetUp.join(' or ') + ' note';
    const wrong = [];
    for (const [line, tip] of found) {
      const name = line.getAttribute('aria-label') ?? line.querySelector('h3')?.innerText;
      const send = line.querySelector('.wallet-send');
      if (line.querySelector('.balance')) wrong.push(name + ': shows a balance');
      if (send && !send.disabled) wrong.push(name + ': Send is enabled');
      // A note with a step sends to Settings, where it is; one with none
      // (D34) says the wallet can no longer act, and sends nowhere.
      const step = !t.noStep.includes(tip.getAttribute('aria-label'));
      if (step && send && !/Settings first\.$/.test(send.title)) wrong.push(name + ': Send says "' + send.title + '"');
      if (step && !/Settings\.$/.test(tip.getAttribute('data-tip') ?? '')) wrong.push(name + ': its note does not send to Settings');
      if (!step && !/no longer act|cannot be used/.test(tip.getAttribute('data-tip') ?? '')) wrong.push(name + ': its note does not say it can no longer act');
      if (button(t.initialize, line.closest('li')) || button(t.createNonce, line.closest('li'))) wrong.push(name + ': a step of its own');
    }
    if (wrong.length) return wrong.join('; ');
    const vector = found.find(([, tip]) => tip.getAttribute('aria-label') === t.notSetUp[0]);
    if (!vector) return 'ok, no Vector wallet read yet: ' + found.length;
    vector[1].scrollIntoView({ block: 'center' });
    vector[1].focus();
    vector[1].click();
    await w(500);
    return 'ok: ' + found.length;
  `);
  console.log(`wallets: not set up: ${unset}`);
  if (!String(unset).startsWith("ok")) {
    console.error(`wallets: not set up: ${unset}`);
    stop(1);
  }
  if (String(unset).startsWith("ok:")) await shotPage(join(out, "wallets-note-vector.png"));
  await run(`document.activeElement?.blur(); await w(200); return 1;`);
  // The account collapsed: its header and its default wallet's line.
  const folded = await run(`
    const t = ${t};
    const fold = document.querySelector(t.account + ' ' + t.fold);
    if (!fold) return 'no chevron';
    fold.click();
    if (!await until(() => fold.getAttribute('aria-expanded') === 'false')) return 'not collapsed';
    await w(300);
    return 'ok';
  `);
  console.log(`wallets: collapsed: ${folded}`);
  if (folded === "ok") {
    await tall(VIEW.width);
    await shotPage(join(out, "wallets-collapsed.png"));
    await shotAccount("wallets-collapsed-account.png");
    await phoneShot("wallets-collapsed-phone.png");
    await phoneShot("wallets-collapsed-phone-360.png", null, { width: PHONE_NARROW });
    await run(`const t = ${t}; document.querySelector(t.account + ' ' + t.fold)?.click(); await w(300); return 1;`);
  }
  // The end of the list, which a list taller than the shot leaves out: where
  // an entry added last stands.
  await resize(VIEW);
  await evaluate(`(() => { const end = 1e7; window.scrollTo(0, end); document.querySelector('section.page')?.scrollTo?.(0, end); document.querySelector('main')?.scrollTo?.(0, end); return 1; })()`);
  await sleep(500);
  await shotPage(join(out, "wallets-end.png"));
  await resize(VIEW);
  await evaluate(top);
  const opened = await run(`
    const t = ${t};
    ${first}
    ${openSeedForm}
    await w(800);
    return 'ok';
  `);
  if (opened !== "ok") {
    console.error(`wallets: ${opened}`);
    stop(1);
  }
  await shotPage(join(out, "wallets-add.png"));
  await run(`const t = ${JSON.stringify(WALLETS)}; button(t.cancel, document.querySelector(t.dialog))?.click(); await until(() => !document.querySelector(t.dialog)); return 1;`);
  console.log("wallets: wallets.png, wallets-rows.png, wallets-make-default.png, wallets-eps-default.png, wallets-rows-phone.png, wallets-rows-phone-360.png, wallets-rows-phone-longest-360.png, wallets-sub-phone.png, wallets-sub-phone-360.png, wallets-key-alone-phone-360.png, wallets-collapsed-account.png, wallets-phone.png, wallets-phone-key.png, wallets-plus.png, wallets-note.png, wallets-note-vector.png, wallets-collapsed.png, wallets-collapsed-phone.png, wallets-collapsed-phone-360.png, wallets-end.png, wallets-add.png, wallets-key-ask.png, wallets-key-alone.png, wallets-key-vector.png, wallets-vector-details.png");
};

// ---- add-wallet: each form of Add wallet, at desktop and at phone width ----

// What the scenario reads in Add wallet. Where a name changed, the newer is
// first, so the scenario also runs on a build from before it.
const ADD = {
  settings: "Settings", // the sidebar's button
  vectorCard: "Vector wallets", // the Settings card that turned Vector on, in a build that has it
  on: "On",
  create: "Create new",
  existing: "Existing wallet",
  seedKind: "Seed phrase",
  vectorKind: "Vector",
  signerKind: "Programmatic signer",
  source: "Authority key", // the select of where the key comes from
  account: "account", // its option for an account of this vault
  scheme: "Scheme",
  xmss: "XMSS",
  mldsa44: "ML-DSA-44",
  mayo2: "MAYO-2",
  passphrase: "Passphrase",
};
// A phone's width, for the same forms.
const PHONE = { width: 400, height: 860 };
// The desktop window is never narrower than this.
const MIN_WINDOW_WIDTH = 720;

/**
 * Lay the page out `width` wide in a window that is wider, as WebKitGTK's
 * inspector cannot size the page under the window's least width: each
 * stylesheet rule for a width is turned on or off as that width meets it,
 * and the body is held to the width, with what is fixed placed in it. A
 * width of null puts everything back.
 */
const narrow = (width, height) => evaluate(`(() => {
  const kept = window.__driveMedia ??= new Map();
  for (const sheet of document.styleSheets) {
    let rules;
    try { rules = sheet.cssRules; } catch { continue; }
    for (const rule of rules) {
      if (!rule.media) continue;
      const was = kept.get(rule) ?? rule.media.mediaText;
      kept.set(rule, was);
      const m = /^\\((max|min)-width:\\s*(\\d+)px\\)$/.exec(was.trim());
      if (${width} === null) rule.media.mediaText = was;
      else if (m) rule.media.mediaText = (m[1] === 'max' ? ${width} <= +m[2] : ${width} >= +m[2]) ? 'all' : 'not all';
    }
  }
  document.body.style.cssText = ${width} === null ? '' : 'width: ${width}px; height: ${height}px; overflow: hidden; transform: translateZ(0)';
  return true;
})()`);

const addWalletScreen = async () => {
  const pre = `
    const t = ${JSON.stringify({ ...WALLETS, ...ADD })};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    const pick = (select, value) => { if (!select || ![...select.options].some((o) => o.value === value)) return false; select.value = value; select.dispatchEvent(new Event('change', { bubbles: true })); return true; };
    const close = async () => { const d = document.querySelector(t.dialog); if (!d) return; button(t.cancel, d)?.click(); await until(() => !document.querySelector(t.dialog)); };
    const open = async (tab, kind) => {
      await close();
      document.body.scrollTop = 0;
      document.documentElement.scrollTop = 0;
      button(t.add).click();
      const dialog = await until(() => document.querySelector(t.dialog));
      if (!dialog) return null;
      button(tab, dialog)?.click();
      await w(300);
      button(kind, dialog.querySelector('.segmented') ?? dialog)?.click();
      await w(500);
      return dialog;
    };
  `;
  const step = async (name, body) => {
    const got = await run(`${pre} ${body}`);
    if (got !== "ok") {
      console.error(`add-wallet ${name}: ${got}`);
      stop(1);
    }
  };
  // A build from before Vector was always offered turns it on in Settings.
  await step("vector on", `
    const nav = (n) => [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === n);
    nav(t.settings).click();
    const card = await until(() => [...document.querySelectorAll('h3')].find((h) => h.innerText.trim() === t.vectorCard)?.closest('.card'), 3000);
    if (card) {
      button(t.on, card).click();
      await w(500);
    }
    nav(t.nav).click();
    return await until(() => button(t.add)) ? 'ok' : 'no ' + t.add;
  `);
  const typePhrase = (phrase) => `
    const dialog = await open(t.existing, t.seedKind);
    if (!dialog) return 'no dialog';
    type(first(t.label, dialog).querySelector('input'), 'Treasury');
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(phrase)});
    if (!await until(() => dialog.querySelectorAll(t.derived).length >= 2)) return 'no derived accounts';
    await w(800);
    // From the passphrase down: the choice of what the words make, and the
    // numbers or accounts to add.
    // The dialog's body scrolls, and nothing around it.
    const body = dialog.querySelector('.add-wallet-body');
    const from = first([t.passphrase], dialog);
    if (body && from) body.scrollTop += from.getBoundingClientRect().top - body.getBoundingClientRect().top;
    await w(300);
  `;
  const shots = async (suffix, addAccount, clip) => {
    const shot = async (name) => writeFileSync(join(out, `add-${name}${suffix}.png`), await capture(clip));
    await step("seed new", `return await open(t.create, t.seedKind) ? 'ok' : 'no dialog';`);
    await shot("seed-new");
    // Words that are no account here yet: on the second pass the first
    // phrase already is one.
    await step("seed typed", `${typePhrase(addAccount ? PHRASE : PHRASE_2)} return 'ok';`);
    await shot("seed-typed");
    if (addAccount) {
      await step("add account", `
        ${typePhrase(PHRASE)}
        const boxes = dialog.querySelectorAll(t.derived);
        if (!boxes[1].checked) boxes[1].click();
        await w(300);
        const save = t.save.map((n) => button(n, dialog)).find(Boolean);
        if (!save) return 'no save: ' + buttons();
        save.click();
        return await until(() => !document.querySelector(t.dialog), 30000) ? 'ok' : 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
      `);
    }
    // The same words again: their account is here.
    await step("seed here", `${typePhrase(PHRASE)} return 'ok';`);
    await shot("seed-here");
    for (const [kind, name] of [[ADD.vectorKind, "vector"], [ADD.signerKind, "signer"]]) {
      await step(name, `
        const dialog = await open(t.existing, ${JSON.stringify(kind)});
        if (!dialog) return 'no dialog';
        pick(first([t.source], dialog)?.querySelector('select'), t.account);
        await w(1500);
        return 'ok';
      `);
      await shot(name);
    }
    // XMSS, ML-DSA-44, and MAYO-2, whose account takes several transactions.
    for (const [scheme, name] of [[ADD.xmss, "vector-xmss"], [ADD.mldsa44, "vector-mldsa44"], [ADD.mayo2, "vector-mayo2"]]) {
      await step(name, `
        const dialog = await open(t.existing, t.vectorKind);
        if (!dialog) return 'no dialog';
        if (!pick(first([t.scheme], dialog)?.querySelector('select'), ${JSON.stringify(scheme)})) return 'no ' + ${JSON.stringify(scheme)};
        await w(300);
        pick(first([t.source], dialog)?.querySelector('select'), t.account);
        await w(1500);
        return 'ok';
      `);
      await shot(name);
    }
    await step("close", `await close(); return 'ok';`);
  };
  await shots("", true);
  if (windows || PHONE.width >= MIN_WINDOW_WIDTH) {
    await resize(PHONE);
    await shots("-phone", false);
  } else {
    await resize({ width: MIN_WINDOW_WIDTH, height: PHONE.height });
    await narrow(PHONE.width, PHONE.height);
    await shots("-phone", false, { x: 0, y: 0, ...PHONE });
    await narrow(null, null);
  }
  await resize(VIEW);
  console.log("add-wallet: add-*.png and add-*-phone.png");
};

// ---- vector-close: a Vector wallet's Settings, and closing it ----

// What Review and Sign says on an instruction whose program it has no IDL
// for. The app ships Vector's IDLs for devnet only, so on a local validator
// its rows are explained only when the validator holds the programs'
// program-metadata IDL accounts, cloned from devnet.
const NO_IDL = "No IDL for this program";
const NO_IDL_HELP =
  `Review and Sign says "${NO_IDL}" on the Vector programs' rows, so the Verify row cannot be found by its name: ` +
  "start solana-test-validator with --url devnet and a --clone of each Vector program's IDL account, as AGENTS.md lists under vector-close";

// What the scenario reads in Settings, Add wallet, a wallet's Settings and
// on Sign. The pull requests that change them change this table.
const VECTOR = {
  createRow: "Set up vector", // the IDL's words for an Initialize, on Review and Sign
  verifyRow: "Verify", // and for a verifier's Verify
  settingsNav: "Settings",
  vectorCard: "Vector wallets", // the Settings card's h3, whose On turned them on, in a build that has it
  on: "On",
  customRpc: "custom", // the cluster select's value
  rpcUrl: "RPC URL", // field
  useRpc: "Use this RPC",
  walletsNav: "Wallets",
  add: "Add wallet",
  dialog: ".modal.add-wallet",
  existing: "Existing wallet",
  vectorTab: "Vector",
  label: "Label",
  authority: "Authority key", // a select: "wallet" is a wallet of this device
  wallet: "Wallet", // its picker
  save: "Add Vector wallet",
  settingsOf: (label) => `Settings of ${label}`, // the gear's aria-label
  initialize: "Initialize",
  section: "section.vector-close",
  close: "Close",
  closeAndSign: "Close and sign",
  submit: "Submit",
  landed: "It landed.",
  cancel: "Cancel",
  nextStep: "Next step", // Submit's button for the next transaction of a run
  clear: "Clear", // and its button that leaves the run
  lastStep: "That was the last", // what Submit says once a creation's last transaction landed
  partWay: "Part way created", // the note of an account part way created, on its row and in Settings
  partWayLeft: "at least 4 more transactions finish it", // what it, the key's dialog and the one after the add say two of six in
  partWayChip: "part way · at least 4 left", // and the + says
  finishLine: "Transaction 1 of the 4 that finish", // Review and Sign's line, for a run begun part way
  creationLine: ".creation-step", // Review and Sign's line: which transaction of a creation is on screen
  menu: "More actions", // a line's three dots, by its accessible name
  remove: "Remove", // a wallet's menu item, which asks first
  removeWallet: "Remove", // and the button that asks
  removeKey: "Remove key", // a key line's menu item
  keyLine: ".key-line", // a key's line, by its accessible name, the scheme first
  keyAsk: ".modal.vector-ask", // the dialog after a key is added
  initAsk: ".modal.init-ask", // the dialog after a wallet is added
  goOn: "Continue", // its button for an account part way
  notNow: "Not now",
  addVector: "Add Vector wallet",
  migrateSection: "section.vector-migrate", // Move to another key, in a Vector wallet's Settings
  migrateKey: "#vector-migrate-key", // its key select
  migrateTo: "Move to this key", // its first button
  migrateSign: "Move and sign", // and the one after it, which opens Review and Sign
  migrateRow: "Migrate vector", // the IDL's words for a Migrate, on Review and Sign
};
const rpcUrl = process.env.DRIVE_RPC;
// The account the second pass adds, of the public test phrase.
const ACCOUNT = "Drive account";
// The account the second pass makes from new words, for a fresh XMSS key.
const FRESH = "Drive new words";
/** Ask the DRIVE_RPC validator for an airdrop of `sol` to `address`. */
const airdrop = async (address, sol) => {
  const ask = async (method, params) => (await (await fetch(rpcUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  })).json()).result;
  const signature = await ask("requestAirdrop", [address, Math.round(sol * 1e9)]);
  for (let i = 0; i < 60; i++) {
    const status = (await ask("getSignatureStatuses", [[signature]]))?.value?.[0];
    if (status?.confirmationStatus === "confirmed" || status?.confirmationStatus === "finalized") return true;
    await sleep(500);
  }
  return false;
};
// The `-phone` shots are sized to `PHONE`. On Linux the window is no narrower
// than the desktop app's least, 720 px, and WebKitGTK's inspector cannot size
// the page, so there they are that narrowest window.
/** Screenshot the open wallet Settings dialog, its section scrolled into view. */
const shotSettings = async (name, phone = false) => {
  await evaluate(`(() => { const d = document.querySelector('.wallet-dialog'); const s = document.querySelector(${JSON.stringify(VECTOR.section)}); if (d && s) d.scrollTop = Math.max(0, s.offsetTop - d.offsetTop - 24); else if (d) d.scrollTop = 0; return 1; })()`);
  await sleep(300);
  await shotPage(join(out, `${name}${phone ? "-phone" : ""}.png`));
};

/** What the Vector screens share: DRIVE_RPC used (and Vector turned on, in
 * a build from before it was always offered), the payer funded, and the
 * steps they take, each logging under `tag`. */
const vectorHelpers = async (tag) => {
  const t = `const t = ${JSON.stringify({ ...VECTOR, settingsOf: undefined })}; const settingsOf = ${VECTOR.settingsOf.toString()};`;
  const nav = (name) => `[...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === ${JSON.stringify(name)})`;
  // Use DRIVE_RPC when set. A build from before Vector was always offered
  // turns it on in Settings.
  const turnedOn = await run(`
    ${t}
    const nav = ${nav(VECTOR.settingsNav)};
    if (!nav) return 'no ' + t.settingsNav + ': ' + buttons();
    nav.click();
    const card = await until(() => [...document.querySelectorAll('.card')].find((c) => c.querySelector('h3')?.innerText.trim() === t.vectorCard), 3000);
    if (card) {
      button(t.on, card).click();
      await w(500);
    }
    if (${JSON.stringify(rpcUrl ?? "")}) {
      const select = [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === t.customRpc));
      select.value = t.customRpc;
      select.dispatchEvent(new Event('change', { bubbles: true }));
      const url = await until(() => field(t.rpcUrl)?.querySelector('input'));
      if (!url) return 'no ' + t.rpcUrl + ' field';
      type(url, ${JSON.stringify(rpcUrl ?? "")});
      await w(300);
      button(t.useRpc)?.click();
      await w(2000);
    }
    return 'ok';
  `);
  if (turnedOn !== "ok") {
    console.error(`${tag}: ${turnedOn}`);
    stop(1);
  }
  if (rpcUrl && !(await airdrop(b58encode(payer), 10))) {
    console.error(`${tag}: no airdrop from ${rpcUrl}`);
    stop(1);
  }
  /** Add a Vector wallet `label` of the Ed25519 key of wallet `keyOf`. */
  const addVector = async (label, keyOf) => {
    const added = await run(`
      ${t}
      ${nav(VECTOR.walletsNav)}.click();
      if (!await until(() => button(t.add))) return 'no ' + t.add + ': ' + buttons();
      button(t.add).click();
      const dialog = await until(() => document.querySelector(t.dialog));
      if (!dialog) return 'no dialog';
      button(t.existing, dialog)?.click();
      await w(300);
      const tab = await until(() => button(t.vectorTab, dialog));
      if (!tab) return 'no ' + t.vectorTab + ' tab: ' + buttons();
      tab.click();
      if (!await until(() => field(t.authority, dialog))) return 'no Vector form: ' + buttons();
      const name = field(t.label, dialog).querySelector('input');
      type(name, ${JSON.stringify(label)});
      const authority = field(t.authority, dialog)?.querySelector('select');
      if (!authority) return 'no ' + t.authority + ' in ' + [...dialog.querySelectorAll('label')].map((l) => l.innerText.split('\\n')[0]).join(' | ');
      authority.value = 'wallet';
      authority.dispatchEvent(new Event('change', { bubbles: true }));
      await w(300);
      const picker = [...dialog.querySelectorAll('.picker')].find((p) => p.querySelector('label, .picker-label')?.innerText.trim().startsWith(t.wallet));
      if (picker && !picker.querySelector('.picker-button').innerText.includes(${JSON.stringify(keyOf)})) {
        picker.querySelector('.picker-button').click();
        await w(200);
        [...picker.querySelectorAll('.picker-menu button, .picker-menu [role=option]')].find((b) => b.innerText.includes(${JSON.stringify(keyOf)}))?.click();
        await w(300);
      }
      button(t.save, dialog).click();
      if (!await until(() => !document.querySelector(t.dialog))) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
      await w(1000);
      return 'ok';
    `);
    if (added !== "ok") {
      console.error(`${tag}: ${label}: ${added}`);
      stop(1);
    }
  };
  /** Open the Settings of wallet `label`, and wait for its section to read. */
  const openSettings = async (label) => run(`
    ${t}
    ${nav(VECTOR.walletsNav)}.click();
    const gear = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === settingsOf(${JSON.stringify(label)}) && visible(b)));
    if (!gear) return 'no settings of ${label}: ' + buttons();
    gear.click();
    if (!await until(() => document.querySelector('.wallet-dialog'))) return 'no dialog';
    await w(1500);
    await until(() => !document.querySelector(t.section)?.innerText.includes('Reading'), 20000);
    await w(500);
    return 'ok';
  `);
  const closeSettings = () => run(`${t} button(t.cancel, document.querySelector('.wallet-dialog'))?.click(); await w(400); return 1;`);
  /** Sign the transaction on Sign with this device's keys, submit it, and
   * wait for it to land. */
  const signAndSubmit = () => run(`
    ${t}
    const done = async () => {
      // Once sent, it lands or says why not: never press again meanwhile.
      if (!await until(() => document.body.innerText.includes(t.landed) || document.body.innerText.includes('It did not land'), 60000)) return 'no outcome';
      if (!document.body.innerText.includes(t.landed)) return document.querySelector('.submit-progress')?.innerText ?? 'did not land';
      await w(1000);
      [...document.querySelectorAll('.submit-progress button')].find((b) => visible(b) && /Close|Done|Hide/.test(b.innerText))?.click();
      await w(500);
      return 'ok';
    };
    for (let i = 0; i < 40; i++) {
      if (document.querySelector('.submit-progress')) return await done();
      const enabled = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.disabled && !b.closest('nav'));
      const submit = enabled.find((b) => b.innerText.trim() === t.submit);
      const sign = enabled.find((b) => /^Sign( transaction| authorization)?( and submit)?( \\(\\d+\\))?$/.test(b.innerText.trim()));
      (submit ?? sign)?.click();
      await w(1500);
    }
    return 'not sent: ' + buttons();
  `);
  /** Shoot Review and Sign once the IDLs of its programs are read, with the
   * first instruction whose card holds `text` at the top. */
  const shotReview = async (name, text, top = null) => {
    const where = await run(`
      ${t}
      if (!await until(() => [...document.querySelectorAll('.ix-card')].some((c) => c.innerText.includes(${JSON.stringify(text)})), 30000)) return document.body.innerText.includes(${JSON.stringify(NO_IDL)}) ? ${JSON.stringify(NO_IDL_HELP)} : 'no instruction with ' + ${JSON.stringify(text)};
      await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
      await w(1500);
      const first = ${JSON.stringify(top)} && document.querySelector(${JSON.stringify(top)});
      if (${JSON.stringify(top)} && !first) return 'no ' + ${JSON.stringify(top)};
      (first ?? [...document.querySelectorAll('.ix-card')].find((c) => c.innerText.includes(${JSON.stringify(text)}))).scrollIntoView({ block: 'start' });
      if (first) return 'ok: ' + first.innerText.replace(/\\s+/g, ' ');
      await w(500);
      return 'ok';
    `);
    console.log(`${tag}: ${name}: ${where}`);
    await shotPage(join(out, `${name}.png`));
  };
  const must = async (what, said) => {
    if (said !== "ok") {
      console.error(`${tag}: ${what}: ${said}`);
      // What the window showed, for the failure.
      await shotPage(join(out, "vector-close-failed.png"));
      stop(1);
    }
  };

  return { t, nav, addVector, openSettings, closeSettings, signAndSubmit, shotReview, must };
};

// ---- vector-migrate: a Vector wallet moved to another key ----

const vectorMigrateScreen = async () => {
  if (!rpcUrl) {
    console.error("vector-migrate: needs DRIVE_RPC, a local validator as for vector-close: only a created account can be moved");
    stop(1);
  }
  const { t, nav, addVector, openSettings, closeSettings, signAndSubmit, shotReview, must } = await vectorHelpers("vector-migrate");
  /** Screenshot the open Settings, Move to another key scrolled into view. */
  const shotMigrate = async (name, phone = false) => {
    await evaluate(`(() => { const d = document.querySelector('.wallet-dialog'); const s = document.querySelector(${JSON.stringify(VECTOR.migrateSection)}); if (d && s) d.scrollTop = Math.max(0, s.offsetTop - d.offsetTop - 24); return 1; })()`);
    await sleep(300);
    await shotPage(join(out, `${name}${phone ? "-phone" : ""}.png`));
  };
  /** The keys Move to another key offers, as its select lists them. */
  const offered = () => run(`
    ${t}
    const select = await until(() => document.querySelector(t.migrateKey), 15000);
    return select ? [...select.options].map((o) => o.innerText.trim()).filter((o) => o && !o.endsWith('…')).join(' | ') : 'no ' + t.migrateKey;
  `);

  await addVector("Vector", "Main");
  await must("settings", await openSettings("Vector"));
  await must("initialize", await run(`${t} button(t.initialize, document.querySelector('.wallet-dialog'))?.click(); await w(1500); return 1;`) && "ok");
  await must("initialize", await signAndSubmit());
  // The key it moves to: a hot wallet of a public test key, 32 bytes of 3.
  await must("other key", await run(`
    ${t}
    ${nav(VECTOR.walletsNav)}.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    button('Private key', dialog)?.click();
    await w(300);
    type(field('Label', dialog).querySelector('input'), 'Other');
    type(field('Private key', dialog).querySelector('textarea'), '${Buffer.alloc(32, 3).toString("hex")}');
    await w(300);
    button('Save wallet', dialog).click();
    return await until(() => !document.querySelector(t.dialog)) ? 'ok' : 'dialog stayed open';
  `));
  // The program moves an account only in a later slot than it was made in.
  await sleep(2000);
  await run(`${nav(VECTOR.walletsNav)}.click(); await w(1500); return 1;`);
  await shotPage(join(out, "vector-migrate-before.png"));
  await must("settings", await openSettings("Vector"));
  console.log(`vector-migrate: offered before: ${await offered()}`);
  await shotMigrate("vector-migrate-settings");
  await must("choose", await run(`
    ${t}
    const select = document.querySelector(t.migrateKey);
    const option = [...select.options].find((o) => o.innerText.includes('Other'));
    if (!option) return 'Other is not offered: ' + [...select.options].map((o) => o.innerText).join(' | ');
    select.value = option.value;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    await w(400);
    const go = button(t.migrateTo, document.querySelector(t.migrateSection));
    if (!go || go.disabled) return 'no ' + t.migrateTo;
    go.click();
    await w(400);
    return 'ok';
  `));
  await shotMigrate("vector-migrate-confirm");
  await resize(PHONE);
  await shotMigrate("vector-migrate-confirm", true);
  await resize(VIEW);
  await must("move", await run(`
    ${t}
    button(t.migrateSign, document.querySelector(t.migrateSection))?.click();
    if (!await until(() => !document.querySelector('.wallet-dialog'), 20000)) return document.querySelector(t.migrateSection)?.querySelector('.error')?.innerText ?? 'Settings stayed open';
    return 'ok';
  `));
  await shotReview("vector-migrate-review", VECTOR.migrateRow);
  await must("move", await signAndSubmit());
  // The Wallets list reads the account moved to Other's key and lists the
  // wallet under it; Main's key is then free to take it.
  let after = "";
  for (let i = 0; i < 10 && !after.includes("Main"); i++) {
    await run(`${nav(VECTOR.walletsNav)}.click(); await w(3000); return 1;`);
    await must("settings", await openSettings("Vector"));
    after = await offered();
    await closeSettings();
  }
  console.log(`vector-migrate: offered after: ${after}`);
  if (!after.includes("Main") || after.includes("Other")) {
    console.error("vector-migrate: the wallet did not take Other's key");
    stop(1);
  }
  await run(`${nav(VECTOR.walletsNav)}.click(); await w(1500); return 1;`);
  await shotPage(join(out, "vector-migrate-moved.png"));
  await must("settings", await openSettings("Vector"));
  await shotMigrate("vector-migrate-after");
  await closeSettings();
  console.log("vector-migrate: vector-migrate-before, vector-migrate-settings, vector-migrate-confirm (with -phone), vector-migrate-review, vector-migrate-moved, vector-migrate-after");
};

const vectorCloseScreen = async () => {
  const { t, nav, addVector, openSettings, closeSettings, signAndSubmit, shotReview, must } = await vectorHelpers("vector-close");
  await addVector("Vector", "Main");
  await must("settings", await openSettings("Vector"));
  await shotSettings("vector-settings-new");
  if (!rpcUrl) {
    await closeSettings();
    console.log("vector-close: vector-settings-new.png (no DRIVE_RPC: the account is not created)");
    return;
  }
  // Create the account, then leave SOL at the wallet's address.
  await must("initialize", await run(`${t} button(t.initialize, document.querySelector('.wallet-dialog'))?.click(); await w(1500); return 1;`) && "ok");
  await must("initialize", await signAndSubmit());
  // The wallet's address, as its card shows it.
  const vectorAddress = await run(`
    ${nav(VECTOR.walletsNav)}.click();
    await w(1000);
    const name = [...document.querySelectorAll('main *, section *')].find((e) => e.children.length === 0 && e.innerText?.trim() === 'Vector' && !e.closest('nav, header, button, .modal'));
    let card = name;
    while (card && !card.querySelector('code')) card = card.parentElement;
    const shown = card?.querySelector('code')?.innerText.trim();
    return /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(shown ?? '') ? shown : null;
  `);
  if (!vectorAddress) console.log("vector-close: the wallet's address was not found on its card; no SOL left at it");
  else await airdrop(vectorAddress, 0.25);
  await must("settings", await openSettings("Vector"));
  await shotSettings("vector-close-holds");
  await resize(PHONE);
  await shotSettings("vector-close-holds", true);
  await resize(VIEW);
  await closeSettings();

  // A second wallet, created and left empty, then closed.
  const other = await run(`
    button('${VECTOR.add}').click();
    const dialog = await until(() => document.querySelector('${VECTOR.dialog}'));
    button('Private key', dialog)?.click();
    await w(300);
    type(field('Label', dialog).querySelector('input'), 'Other');
    type(field('Private key', dialog).querySelector('textarea'), '${Buffer.alloc(32, 2).toString("hex")}');
    await w(300);
    button('Save wallet', dialog).click();
    return await until(() => !document.querySelector('${VECTOR.dialog}')) ? 'ok' : 'dialog stayed open';
  `);
  await must("second key", other);
  // It pays for its own Vector wallet: the authority key pays unless another is chosen.
  const otherKey = crypto.createPublicKey(crypto.createPrivateKey({
    key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), Buffer.alloc(32, 2)]),
    format: "der",
    type: "pkcs8",
  })).export({ format: "der", type: "spki" }).subarray(-32);
  await airdrop(b58encode(otherKey), 2);
  await addVector("Emptied", "Other");
  await must("settings", await openSettings("Emptied"));
  await must("initialize", await run(`${t} button(t.initialize, document.querySelector('.wallet-dialog'))?.click(); await w(1500); return 1;`) && "ok");
  await must("initialize", await signAndSubmit());
  // The program closes it only in a later slot than it was created in.
  await sleep(2000);
  await must("settings", await openSettings("Emptied"));
  await shotSettings("vector-close-empty");
  await must("close", await run(`${t} button(t.close, document.querySelector(t.section))?.click(); await w(800); return 'ok';`));
  await shotSettings("vector-close-confirm");
  await resize(PHONE);
  await shotSettings("vector-close-confirm", true);
  await resize(VIEW);
  await must("close", await run(`${t} button(t.closeAndSign, document.querySelector(t.section))?.click(); await w(2000); return document.querySelector(t.section)?.querySelector('.error')?.innerText ?? 'ok';`));
  await must("close", await signAndSubmit());
  await must("settings", await openSettings("Emptied"));
  await shotSettings("vector-close-closed");
  await resize(PHONE);
  await shotSettings("vector-close-closed", true);
  await resize(VIEW);
  await closeSettings();
  console.log("vector-close: vector-settings-new, vector-close-holds, vector-close-empty, vector-close-confirm, vector-close-closed");

  // The same for wallets of an account: Vector · Ed25519 of an account of
  // the public test phrase, and Vector · XMSS of one made from new words,
  // each added from the list, created, emptied with Move everything out,
  // closed, and its section read as Settings opens, in this session with
  // the vault open, then again.
  const keyAddress = await run(`
    const t = ${JSON.stringify(WALLETS)};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    ${nav(VECTOR.walletsNav)}.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no ' + t.phrase + ' field';
    type(first(t.label, dialog).querySelector('input'), ${JSON.stringify(ACCOUNT)});
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 1 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    await w(300);
    const key = [...dialog.querySelectorAll('.derive-row code')].map((c) => c.innerText.trim()).find((s) => !s.startsWith('m/'));
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1000);
    return key;
  `);
  if (!/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(keyAddress ?? "")) {
    console.error(`vector-close: account: ${keyAddress}`);
    stop(1);
  }
  // The account's Key pays for its Vector wallets.
  await airdrop(keyAddress, 5);
  /** Add kind `name` of the account from the + on its card's header. A
   * post-quantum Vector wallet is of a key: where the + offers no such
   * wallet, its key is added from the + first, and the wallet from the
   * dialog that asks for it. */
  // An account's XMSS wallet is asked about before it is added, on every
  // device: the account of words made here (FRESH) answers No, only this
  // device, so its key signs from its first leaf; the account of the public
  // phrase answers Yes, or not sure, and comes in restored.
  const addKind = (name, of = ACCOUNT) => run(`
    const t = ${JSON.stringify(WALLETS)};
    const answer = ${JSON.stringify(of === FRESH ? RESTORED.no : RESTORED.yes)};
    // Added, once the question asked before an XMSS wallet is answered.
    const added = async (had) => {
      const outcome = await until(() => rows() > had ? 'added' : document.querySelector(${JSON.stringify(RESTORED.ask)}) ? 'asked' : null, 60000);
      if (outcome !== 'asked') return outcome === 'added';
      const ask = document.querySelector(${JSON.stringify(RESTORED.ask)});
      const pick = await until(() => { const b = button(answer, ask); return b && !b.disabled && b; });
      if (!pick) return false;
      pick.click();
      return !!await until(() => rows() > had, 60000);
    };
    const account = () => [...document.querySelectorAll(t.account)].find((a) => a.querySelector(t.accountHead)?.innerText.includes(${JSON.stringify(of)}));
    if (!account()) return 'no account ${of}';
    // The account's rows of that kind: one more once it is added.
    const rows = () => [...account().querySelectorAll(t.row)].filter((r) => r.querySelector(t.rowKind)?.innerText.trim() === ${JSON.stringify(name)} || (r.getAttribute('aria-label') ?? '').endsWith(' · ' + ${JSON.stringify(name)})).length;
    const had = rows();
    const item = async (text) => {
      const plus = account().querySelector(t.accountHead + ' ' + t.plus);
      if (!plus) return null;
      plus.click();
      const found = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => k.querySelector(t.kindName)?.innerText.trim() === text));
      if (!found || found.disabled) {
        document.querySelector('.pane-menu-backdrop')?.click();
        await w(200);
        return null;
      }
      return found;
    };
    let kind = await item(${JSON.stringify(name)});
    const scheme = ${JSON.stringify(name)}.startsWith('Vector · ') ? ${JSON.stringify(name)}.slice('Vector · '.length) : null;
    if (!kind && scheme) {
      const key = await item(scheme);
      if (!key) return 'no ${name} and no key of it to add';
      key.click();
      // A key that is a wallet too (ML-DSA-44) says so first.
      const first = await until(() => document.querySelector(t.ask) || document.querySelector(t.typedAsk), 60000);
      if (first?.matches(t.typedAsk)) button(t.typedAdd, first).click();
      const ask = await until(() => document.querySelector(t.ask), 60000);
      if (!ask) return 'no dialog after the key: ' + (account().querySelector('.error')?.innerText ?? '');
      button(t.addVector, ask).click();
      if (!await added(had)) return '${name} was not added: ' + (account().querySelector('.error')?.innerText ?? '');
      await notNowInit();
      await w(1000);
      return 'ok';
    }
    if (!kind) return 'no ${name} to add';
    kind.click();
    if (!await added(had)) return '${name} was not added: ' + (account().querySelector('.error')?.innerText ?? '');
    await notNowInit();
    await w(1000);
    return 'ok';
  `);
  const gearOf = (name, of) => `[...document.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Settings of ') && b.getAttribute('aria-label').includes(${JSON.stringify(of)}) && b.getAttribute('aria-label').endsWith(${JSON.stringify(name)}) && visible(b))`;
  const labelOf = (name, of) => run(`return ${gearOf(name, of)}?.getAttribute('aria-label').slice('Settings of '.length) ?? null;`);
  /** The open Settings dialog, in a line: its close section, or what it shows. */
  const readSettings = () => run(`
    const d = document.querySelector('.wallet-dialog');
    if (!d) return 'no dialog';
    const s = d.querySelector(${JSON.stringify(VECTOR.section)});
    const initialize = !!button(${JSON.stringify(VECTOR.initialize)}, d);
    return (s ? 'section: ' + s.innerText.replace(/\\s+/g, ' ').slice(0, 160) : 'no section') + (initialize ? ' | Initialize offered' : '');
  `);
  /** The address of wallet `label`, as its card on the Wallets screen shows it. */
  const addressOf = (label) => run(`
    ${nav(VECTOR.walletsNav)}.click();
    await w(1000);
    // Its card: the one its Settings button is on.
    let card = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === 'Settings of ' + ${JSON.stringify(label)} && visible(b)));
    while (card && !card.querySelector('code')) card = card.parentElement;
    const shown = card?.querySelector('code')?.innerText.trim();
    return /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(shown ?? '') ? shown : null;
  `);
  /** Open the Settings of wallet `label`, press Move everything out, and
   * start the move to Main: it waits on the Sign screen. */
  const moveOut = async (label) => {
    await must("settings", await openSettings(label));
    return run(`
      const out = await until(() => button('Move everything out', document.querySelector('.wallet-dialog')), 20000);
      if (!out) return 'no Move everything out: ' + buttons();
      out.click();
      const migrate = await until(() => document.querySelector('.modal.migrate'));
      if (!migrate) return 'no Migrate';
      await w(800);
      const to = [...migrate.querySelectorAll('label, .picker')].find((l) => l.innerText.trim().startsWith('To'))?.querySelector('input');
      if (!to) return 'no To field';
      to.focus();
      type(to, ${JSON.stringify(b58encode(payer))});
      // Main, from the picker's list.
      const main = await until(() => [...migrate.querySelectorAll('.picker-menu button')].find((b) => b.innerText.includes(${JSON.stringify(b58encode(payer).slice(0, 5))})));
      if (!main) return 'Main not offered as To';
      main.click();
      const go = await until(() => { const b = [...migrate.querySelectorAll('.btn-row button')].find((b) => b.innerText.trim() === 'Migrate'); return b && !b.disabled && b; }, 30000);
      if (!go) return 'Migrate not enabled: ' + migrate.innerText.slice(0, 400);
      go.click();
      await w(2000);
      return 'ok';
    `);
  };
  const closeAccountKind = async (name, shot, of = ACCOUNT, added = false, created = null, steps = null) => {
    if (!added) await must(`add ${name}`, await addKind(name, of));
    const label = await labelOf(name, of);
    if (!label) await must(name, `no settings of ${name}`);
    await must("settings", await openSettings(label));
    console.log(`vector-close: ${label}: ${await run(`return document.querySelector('.wallet-dialog')?.innerText.match(/Pays fees\\s*([^\\n]*)/)?.[0] ?? 'no Pays fees line';`)}`);
    if (steps) await steps.before(label);
    await must("initialize", await run(`${t} button(t.initialize, document.querySelector('.wallet-dialog'))?.click(); await w(1500); return 1;`) && "ok");
    // The wallet created and then sending is shot on Review and Sign too:
    // its creation's rows, and its signature's.
    const review = created && created.replace("-created", "-review");
    if (review) await shotReview(`${review}-create`, VECTOR.createRow);
    if (steps) await steps.create(label);
    else await must(`initialize ${name}`, await signAndSubmit());
    await sleep(2000);
    if (created) {
      // Its Settings once the account is created, before anything else.
      await must("settings", await openSettings(label));
      const read = await readSettings();
      console.log(`vector-close: ${label} created: ${read}`);
      if (read.includes("Initialize offered")) await must(`initialize ${name}`, "Initialize is still offered after it landed");
      await shotSettings(created);
      await resize(PHONE);
      await shotSettings(created, true);
      await resize(VIEW);
      await closeSettings();
    }
    // SOL left at the wallet's address, moved out with Migrate to Main, as
    // a person empties a wallet before closing it.
    const address = await addressOf(label);
    const funded = address && (await airdrop(address, 0.05));
    // The wallet created here has to send: nothing but its key signs that.
    if (created && !funded) await must("airdrop", `no SOL reached ${address ?? "its address"}`);
    if (funded) {
      await must("move out", await moveOut(label));
      if (review) await shotReview(`${review}-send`, VECTOR.verifyRow);
      // The wallet's key signs the move: a send from it, through its account.
      await must("move out", await signAndSubmit());
      console.log(`vector-close: ${label}: sent what its address held to Main`);
      await run(`const m = document.querySelector('.modal.migrate'); if (m) { [...m.querySelectorAll('button')].find((b) => /^(Close|Cancel)$/.test(b.innerText.trim()))?.click(); } await w(500); return 1;`);
      await sleep(2000);
    } else {
      console.log(`vector-close: ${label}: no SOL left at its address`);
    }
    await must("settings", await openSettings(label));
    await must("close", await run(`${t} const b = button(t.close, document.querySelector(t.section)); if (!b || b.disabled) return 'Close not offered: ' + (document.querySelector(t.section)?.innerText ?? 'no section'); b.click(); await w(800); return 'ok';`));
    await must("close", await run(`${t} button(t.closeAndSign, document.querySelector(t.section))?.click(); await w(2000); return document.querySelector(t.section)?.querySelector('.error')?.innerText ?? 'ok';`));
    await must(`close ${name}`, await signAndSubmit());
    // The same session, the vault still open.
    const asked = Date.now();
    await must("settings", await openSettings(label));
    console.log(`vector-close: ${label}: Settings read in ${Date.now() - asked} ms`);
    const first = await readSettings();
    console.log(`vector-close: ${label} after its close: ${first}`);
    await shotSettings(shot);
    await closeSettings();
    await must("settings", await openSettings(label));
    console.log(`vector-close: ${label} reopened: ${await readSettings()}`);
    await closeSettings();
    if (!first.includes("Its account is closed")) {
      console.error(`vector-close: ${label}: the close is not recognised in this session`);
      stop(1);
    }
  };
  // A second account, from words made here (never shown to this script), so
  // that its XMSS key is a fresh one that can sign: one restored from a
  // phrase signs nothing until it is rotated. Its key is added first, so the
  // vault holds it while the Ed25519 close is read, as in a person's vault
  // with every kind added.
  const fresh = await run(`
    const t = ${JSON.stringify(WALLETS)};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    ${nav(VECTOR.walletsNav)}.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button('Create new', dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    await w(300);
    button('24 words', dialog)?.click();
    await w(300);
    const name = await until(() => first(t.label, dialog)?.querySelector('input'));
    if (!name) return 'no account name field';
    type(name, ${JSON.stringify(FRESH)});
    const written = [...dialog.querySelectorAll('label.check')].find((l) => l.innerText.includes('I wrote the words down'))?.querySelector('input');
    if (!written) return 'no written checkbox';
    if (!written.checked) written.click();
    await w(300);
    const save = await until(() => { const b = ["Create account", ...t.save].map((n) => button(n, dialog)).find(Boolean); return b && !b.disabled && b; });
    if (!save) return 'no save: ' + buttons();
    save.click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1000);
    return 'ok';
  `);
  await must("fresh account", fresh);
  const freshKey = await run(`
    const t = ${JSON.stringify(WALLETS)};
    const account = [...document.querySelectorAll(t.account)].find((a) => a.querySelector(t.accountHead)?.innerText.includes(${JSON.stringify(FRESH)}));
    // Its Key, the first address listed under it.
    return [...(account?.querySelectorAll('code') ?? [])].map((c) => c.innerText.trim()).find((s) => /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(s)) ?? null;
  `);
  if (!freshKey) await must("fresh account", "its Key's address was not found");
  await airdrop(freshKey, 5);
  await must("add Vector · XMSS", await addKind("Vector · XMSS", FRESH));
  // The first account's XMSS key too, restored from the public phrase. With
  // it in the vault, every screen that reads the wallets takes seconds to
  // render in a debug build, so a change to the wallets made while the
  // Ed25519 close is read holds the answer back: the section has to show
  // at once all the same.
  await must("add Vector · XMSS", await addKind("Vector · XMSS"));
  await closeAccountKind("Vector · Ed25519", "vector-close-account-ed25519");
  await closeAccountKind("Vector · XMSS", "vector-close-account-xmss", FRESH, true);
  // An ML-DSA-44 wallet of the first account: created by the app in one
  // transaction of three Initializes, sends what its address holds to Main,
  // and closes.
  await closeAccountKind("Vector · ML-DSA-44", "vector-close-account-mldsa44", ACCOUNT, false, "vector-mldsa44-created");
  console.log("vector-close: vector-close-account-ed25519, vector-close-account-xmss, vector-mldsa44-review-create, vector-mldsa44-created, vector-mldsa44-review-send, vector-close-account-mldsa44");

  // A MAYO-2 wallet of the first account, whose account takes six
  // transactions: the first two sent with Next step and left there, the
  // row and Settings read part way, then Initialize goes on from the chain
  // to the last. Then it sends what its address holds to Main and closes.
  /** Sign and submit the transaction on Sign, then each one Next step puts
   * there, until `most` landed or none follows. Leaves Submit with Clear. */
  const createSteps = (most) => run(`
    ${t}
    let landed = 0;
    for (let round = 0; round < 12; round++) {
      let sent = false;
      for (let i = 0; i < 40 && !sent; i++) {
        if (document.querySelector('.submit-progress')) { sent = true; break; }
        const enabled = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.disabled && !b.closest('nav'));
        const submit = enabled.find((b) => b.innerText.trim() === t.submit);
        const sign = enabled.find((b) => /^Sign( transaction| authorization)?( and submit)?( \\(\\d+\\))?$/.test(b.innerText.trim()));
        (submit ?? sign)?.click();
        await w(1500);
      }
      if (!sent) return 'step ' + (landed + 1) + ' not sent: ' + buttons();
      if (!await until(() => document.body.innerText.includes(t.landed) || document.body.innerText.includes('It did not land') || document.body.innerText.includes('It landed, and failed'), 90000)) return 'step ' + (landed + 1) + ': no outcome';
      const said = document.querySelector('.submit-progress')?.innerText ?? '';
      if (!said.includes(t.landed)) return 'step ' + (landed + 1) + ': ' + said;
      landed += 1;
      const next = [...document.querySelectorAll('.submit-progress button')].find((b) => visible(b) && b.innerText.trim() === t.nextStep);
      if (!next || landed >= ${most}) {
        const last = said.includes(t.lastStep);
        button(t.clear, document.querySelector('.submit-progress'))?.click();
        await w(800);
        return 'ok ' + landed + (last ? ' last' : '');
      }
      next.click();
      if (!await until(() => !document.querySelector('.submit-progress'), 30000)) return 'Next step after ' + landed + ': ' + (document.querySelector('.submit-progress')?.innerText ?? '');
      await w(1500);
    }
    return 'too many steps: ' + landed;
  `);
  /** Sign and submit what is on Sign, and wait for it to land: `next` when
   * Submit offers the next transaction of the run, `last` when it says the
   * last landed. Leaves Submit as it is. */
  const submitStep = () => run(`
    ${t}
    let sent = false;
    for (let i = 0; i < 40 && !sent; i++) {
      if (document.querySelector('.submit-progress')) { sent = true; break; }
      const enabled = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.disabled && !b.closest('nav'));
      const submit = enabled.find((b) => b.innerText.trim() === t.submit);
      const sign = enabled.find((b) => /^Sign( transaction| authorization)?( and submit)?( \\(\\d+\\))?$/.test(b.innerText.trim()));
      (submit ?? sign)?.click();
      await w(1500);
    }
    if (!sent) return 'not sent: ' + buttons();
    if (!await until(() => document.body.innerText.includes(t.landed) || document.body.innerText.includes('It did not land') || document.body.innerText.includes('It landed, and failed'), 90000)) return 'no outcome';
    const progress = document.querySelector('.submit-progress');
    const said = progress?.innerText ?? '';
    if (!said.includes(t.landed)) return said;
    progress.scrollIntoView({ block: 'center' });
    await w(800);
    if (said.includes(t.lastStep)) return 'last';
    return [...progress.querySelectorAll('button')].some((b) => visible(b) && b.innerText.trim() === t.nextStep) ? 'next' : 'no Next step: ' + said;
  `);
  /** Remove wallet `label` from this device, from its line's menu. */
  const removeHere = (label) => run(`
    ${t}
    ${nav(VECTOR.walletsNav)}.click();
    await w(1000);
    const gear = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === settingsOf(${JSON.stringify(label)}) && visible(b)));
    if (!gear) return 'no line of ${label}';
    let line = gear;
    while (line && ![...line.querySelectorAll('button')].some((b) => b.getAttribute('aria-label') === t.menu)) line = line.parentElement;
    const more = line && [...line.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === t.menu && visible(b));
    if (!more) return 'no menu on the line of ${label}';
    more.scrollIntoView({ block: 'center' });
    more.click();
    const item = await until(() => [...document.querySelectorAll('button')].find((b) => visible(b) && b.innerText.trim() === t.remove));
    if (!item) return 'no ' + t.remove + ' in its menu';
    item.click();
    const confirm = await until(() => [...document.querySelectorAll('.modal')].find((m) => m.querySelector('h3')?.innerText.startsWith('Remove')));
    if (!confirm) return 'no confirmation';
    button(t.removeWallet, confirm)?.click();
    if (!await until(() => !document.querySelector('[aria-label=' + JSON.stringify(settingsOf(${JSON.stringify(label)})) + ']'), 20000)) return '${label} is still listed';
    await w(800);
    return 'ok';
  `);
  /** Remove the key of `scheme` at the account `of`, from its line's menu. */
  const removeKeyHere = (scheme, of) => run(`
    ${t}
    const account = [...document.querySelectorAll(${JSON.stringify(WALLETS.account)})].find((a) => a.querySelector(${JSON.stringify(WALLETS.accountHead)})?.innerText.includes(${JSON.stringify(of)}));
    if (!account) return 'no account ${of}';
    const lineOf = () => [...account.querySelectorAll(t.keyLine)].find((l) => (l.getAttribute('aria-label') ?? '').startsWith(${JSON.stringify(scheme)}));
    const line = await until(lineOf, 20000);
    if (!line) return 'no ${scheme} key line';
    const more = [...line.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === t.menu);
    if (!more) return 'no menu on the ${scheme} key line';
    more.scrollIntoView({ block: 'center' });
    more.click();
    const item = await until(() => [...document.querySelectorAll('button')].find((b) => visible(b) && b.innerText.trim() === t.removeKey && !b.disabled));
    if (!item) return 'no ' + t.removeKey + ' to press';
    item.click();
    if (!await until(() => !lineOf(), 20000)) return 'the ${scheme} key is still here';
    await w(800);
    return 'ok';
  `);
  /** Open the + of the account `of` and wait for `name`'s status in it. */
  const openPlusAt = (name, of) => run(`
    ${t}
    const account = [...document.querySelectorAll(${JSON.stringify(WALLETS.account)})].find((a) => a.querySelector(${JSON.stringify(WALLETS.accountHead)})?.innerText.includes(${JSON.stringify(of)}));
    const plus = account?.querySelector(${JSON.stringify(WALLETS.accountHead + " " + WALLETS.plus)});
    if (!plus) return 'no + on ${of}';
    plus.scrollIntoView({ block: 'center' });
    plus.click();
    const item = await until(() => [...document.querySelectorAll('.pane-menu-list .add-kind')].find((k) => k.querySelector('.add-kind-name')?.innerText.trim() === ${JSON.stringify(name)}));
    if (!item) return 'no ${name} in the +';
    await until(() => !item.innerText.includes('reading'), 30000);
    await w(500);
    return 'ok: ' + item.innerText.replace(/\\s+/g, ' ');
  `);
  /** Add the key of `scheme` from the + of the account `of`, and read the
   * dialog that follows once it says what the chain has. */
  const addKeyFromPlus = (scheme, of) => run(`
    ${t}
    const account = [...document.querySelectorAll(${JSON.stringify(WALLETS.account)})].find((a) => a.querySelector(${JSON.stringify(WALLETS.accountHead)})?.innerText.includes(${JSON.stringify(of)}));
    const plus = account?.querySelector(${JSON.stringify(WALLETS.accountHead + " " + WALLETS.plus)});
    if (!plus) return 'no + on ${of}';
    plus.scrollIntoView({ block: 'center' });
    plus.click();
    const item = await until(() => [...document.querySelectorAll('.pane-menu-list .add-kind')].find((k) => k.querySelector('.add-kind-name')?.innerText.trim() === ${JSON.stringify(scheme)}));
    if (!item) return 'no ${scheme} key in the +';
    item.click();
    const ask = await until(() => document.querySelector(t.keyAsk), 60000);
    if (!ask) return 'no key dialog';
    await until(() => /begun|nothing at|holds|on chain already|cannot use/.test(document.querySelector(t.keyAsk)?.innerText ?? ''), 30000);
    await w(500);
    return document.querySelector(t.keyAsk).innerText.replace(/\\s+/g, ' ');
  `);
  /** The open Settings, or the row of wallet `label`, as text. */
  const rowNote = (label) => run(`
    ${t}
    ${nav(VECTOR.walletsNav)}.click();
    await w(1000);
    const gear = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === settingsOf(${JSON.stringify(label)}) && visible(b)));
    gear?.scrollIntoView({ block: 'center' });
    // Its line: the row the gear is on, read again until it shows its note.
    // A vault with XMSS keys takes seconds to render in a debug build.
    const lineOf = () => {
      let line = [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === settingsOf(${JSON.stringify(label)}) && visible(b));
      while (line && !line.querySelector('.note-tip')) line = line.parentElement;
      return line;
    };
    const tip = await until(() => [...(lineOf()?.querySelectorAll('.note-tip') ?? [])].find((n) => n.getAttribute('aria-label') === t.partWay), 90000);
    const line = lineOf();
    if (!tip) {
      gear?.scrollIntoView({ block: 'center' });
      return 'no ' + t.partWay + ' note on its row; its notes: ' + [...(line?.querySelectorAll('.note-tip') ?? [])].map((n) => n.getAttribute('aria-label')).join(', ') + '; the row: ' + (gear?.closest('li, .compact-wallet')?.innerText.replace(/\\s+/g, ' ') ?? 'no row');
    }
    const send = line.querySelector('.wallet-send');
    if (send && !send.disabled) return 'Send is enabled part way';
    tip.scrollIntoView({ block: 'center' });
    tip.focus();
    tip.click();
    await w(500);
    return 'ok: ' + (tip.getAttribute('data-tip') ?? '');
  `);
  await closeAccountKind("Vector · MAYO-2", "vector-close-account-mayo2", ACCOUNT, false, "vector-mayo2-created", {
    // Its Settings before: how many transactions, and the rent coming back.
    before: async () => {
      await shotSettings("vector-mayo2-new");
      await resize(PHONE);
      await shotSettings("vector-mayo2-new", true);
      await resize(VIEW);
    },
    create: async (label) => {
      const first = await createSteps(2);
      console.log(`vector-close: ${label}: ${first}`);
      await must("create part way", first === "ok 2" ? "ok" : first);
      // The row and Settings, two of six landed.
      const note = await rowNote(label);
      console.log(`vector-close: ${label} part way: ${note}`);
      if (!String(note).includes(VECTOR.partWayLeft)) await must("part way note", note);
      await shotPage(join(out, "vector-mayo2-row-partway.png"));
      await resize(PHONE);
      await must("part way note", (await rowNote(label)).startsWith("ok") ? "ok" : "no note at a phone's width");
      await shotPage(join(out, "vector-mayo2-row-partway-phone.png"));
      await resize(VIEW);
      await run(`document.activeElement?.blur(); await w(200); return 1;`);
      await must("settings", await openSettings(label));
      const read = await readSettings();
      const said = await run(`return document.querySelector('.wallet-dialog')?.innerText ?? ''`);
      console.log(`vector-close: ${label} Settings part way: ${read}`);
      if (!said.includes(VECTOR.partWayLeft) || !read.includes("Initialize offered")) await must("part way settings", read);
      await shotSettings("vector-mayo2-partway");
      await resize(PHONE);
      await shotSettings("vector-mayo2-partway", true);
      await resize(VIEW);
      await closeSettings();
      // Another device that adds this key finds the account part way: this
      // one, once the wallet and the key are gone from it. The key's dialog
      // and the + say how far it is, and the dialog after the wallet is
      // added offers to go on with it.
      await must("remove the wallet", await removeHere(label));
      await must("remove the key", await removeKeyHere("MAYO-2", ACCOUNT));
      const keyAsk = await addKeyFromPlus("MAYO-2", ACCOUNT);
      console.log(`vector-close: MAYO-2 key part way: ${keyAsk}`);
      if (!String(keyAsk).includes(VECTOR.partWayLeft)) await must("key dialog part way", keyAsk);
      await shotPage(join(out, "vector-mayo2-key-partway.png"));
      await resize(PHONE);
      await sleep(600);
      await shotPage(join(out, "vector-mayo2-key-partway-phone.png"));
      await resize(VIEW);
      await must("not now", await run(`${t} button(t.notNow, document.querySelector(t.keyAsk))?.click(); return await until(() => !document.querySelector(t.keyAsk)) ? 'ok' : 'key dialog stayed open';`));
      const plus = await openPlusAt("Vector · MAYO-2", ACCOUNT);
      console.log(`vector-close: the + part way: ${plus}`);
      if (!String(plus).includes(VECTOR.partWayChip)) await must("+ part way", plus);
      await shotPage(join(out, "vector-mayo2-plus-partway.png"));
      const asked = await run(`
        ${t}
        const item = [...document.querySelectorAll('.pane-menu-list .add-kind')].find((k) => k.querySelector('.add-kind-name')?.innerText.trim() === 'Vector · MAYO-2');
        if (!item) return 'no Vector · MAYO-2 in the +';
        item.click();
        const ask = await until(() => document.querySelector(t.initAsk), 90000);
        if (!ask) return 'not asked';
        await until(() => document.querySelector(t.initAsk)?.innerText.includes('rent,'), 20000);
        return 'asked: ' + document.querySelector(t.initAsk).innerText.replace(/\\s+/g, ' ');
      `);
      console.log(`vector-close: MAYO-2 wallet added part way: ${asked}`);
      if (!String(asked).includes(VECTOR.goOn)) await must("init ask part way", asked);
      await shotPage(join(out, "vector-mayo2-ask-partway.png"));
      await resize(PHONE);
      await sleep(600);
      await shotPage(join(out, "vector-mayo2-ask-partway-phone.png"));
      await resize(VIEW);
      // Continue goes on from the chain: the third of six, which Review and
      // Sign names above its rows.
      await must("continue", await run(`${t} button(t.goOn, document.querySelector(t.initAsk))?.click(); return await until(() => !document.querySelector(t.initAsk), 30000) ? 'ok' : (document.querySelector(t.initAsk)?.querySelector('.error')?.innerText ?? 'dialog stayed open');`));
      await shotReview("vector-mayo2-review-continue", VECTOR.createRow, VECTOR.creationLine);
      const line = await run(`return document.querySelector(${JSON.stringify(VECTOR.creationLine)})?.innerText ?? 'no line'`);
      if (!line.includes(VECTOR.finishLine)) await must("the creation's line", line);
      // Each of the rest signed and sent here, Submit shot with its Next
      // step once and as the last lands.
      let landed = 2;
      let shotNext = false;
      for (;;) {
        const sent = await submitStep();
        if (sent !== "next" && sent !== "last") await must(`step ${landed + 1}`, sent);
        landed += 1;
        if (sent === "next" && !shotNext) {
          await shotPage(join(out, "vector-mayo2-submit-next.png"));
          shotNext = true;
        }
        if (sent === "last") {
          await shotPage(join(out, "vector-mayo2-submit-last.png"));
          await run(`${t} button(t.clear, document.querySelector('.submit-progress'))?.click(); await w(800); return 1;`);
          break;
        }
        await must("next step", await run(`${t} [...document.querySelectorAll('.submit-progress button')].find((b) => visible(b) && b.innerText.trim() === t.nextStep)?.click(); if (!await until(() => !document.querySelector('.submit-progress'), 30000)) return document.querySelector('.submit-progress')?.innerText ?? 'still on Submit'; await w(1500); return 'ok';`));
      }
      console.log(`vector-close: ${label}: ${landed} of 6 landed`);
      await must("create the rest", landed === 6 ? "ok" : `${landed} landed`);
    },
  });
  console.log("vector-close: vector-mayo2-new, vector-mayo2-review-create, vector-mayo2-row-partway, vector-mayo2-partway, vector-mayo2-key-partway, vector-mayo2-plus-partway, vector-mayo2-ask-partway, vector-mayo2-review-continue, vector-mayo2-submit-next, vector-mayo2-submit-last, vector-mayo2-created, vector-mayo2-review-send, vector-close-account-mayo2 (with -phone)");
};


// An account another device shows by its public keys: a Key and its Signer,
// of a throwaway key, under a mark no phrase here has. Never fund it.
const sharedKey = crypto
  .createPublicKey(crypto.createPrivateKey({ key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), Buffer.alloc(32, 7)]), format: "der", type: "pkcs8" }))
  .export({ format: "der", type: "spki" })
  .subarray(-32);
const SHARED_ACCOUNT = JSON.stringify({
  type: "seedKeys",
  label: "Savings",
  mark: "5a".repeat(16),
  sub: 0,
  keys: [
    { role: "address", label: "Savings · Key", key: b58encode(sharedKey) },
    { role: "programmatic", label: "Savings · Signer", key: b58encode(sharedKey) },
  ],
});

/**
 * Copy what `selector` matches into a frame as wide as a phone, with the
 * page's stylesheets, and shoot it into `file`. The desktop window is never
 * narrower than 720px, so this is where the phone's rules apply.
 */
const phoneShot = async (selector, file) => {
  const frame = await run(`
    const source = document.querySelector(${JSON.stringify(selector)});
    if (!source) return null;
    const copy = source.cloneNode(true);
    // What was typed is in the fields' values, not their attributes.
    const typed = [...source.querySelectorAll('input, textarea')];
    [...copy.querySelectorAll('input, textarea')].forEach((el, i) => {
      if (el instanceof HTMLTextAreaElement) el.textContent = typed[i].value;
      else el.setAttribute('value', typed[i].value);
      // And a tick in its property, not its attribute.
      if (typed[i].checked) el.setAttribute('checked', '');
      else el.removeAttribute('checked');
    });
    const head = [...document.querySelectorAll('link[rel=stylesheet], style')].map((e) => e.outerHTML).join('');
    const theme = document.documentElement.getAttribute('data-theme');
    const f = document.createElement('iframe');
    f.id = 'drive-phone';
    f.style.cssText = 'position:fixed;left:0;top:0;width:${PHONE_WIDTH}px;height:2000px;border:0;z-index:99999;background:var(--bg)';
    document.body.appendChild(f);
    const doc = await until(() => f.contentDocument, 5000);
    if (!doc) return null;
    doc.open();
    doc.write('<!doctype html><html' + (theme ? ' data-theme="' + theme + '"' : '') + '><head><meta name="viewport" content="width=device-width">' + head + '<style>.modal-backdrop{position:static!important;min-height:0!important}.modal{max-height:none!important;height:auto!important;overflow:visible!important}.add-wallet-body{overflow:visible!important}</style></head><body><div class="app"><main class="main">' + copy.outerHTML + '</main></div></body></html>');
    doc.close();
    await w(1200);
    const inner = f.contentDocument.querySelector('.modal') ?? f.contentDocument.body;
    const h = Math.min(2000, Math.max(700, inner.scrollHeight + 48));
    f.style.height = h + 'px';
    await w(300);
    return { x: 0, y: 0, width: ${PHONE_WIDTH}, height: h };
  `);
  if (frame) {
    // Only what is in the window is shot: make it as tall as the frame.
    await resize({ width: VIEW.width, height: Math.max(VIEW.height, frame.height) });
    await sleep(500);
    writeFileSync(join(out, file), await capture(frame));
  }
  await evaluate(`(() => { document.getElementById('drive-phone')?.remove(); return 1; })()`);
  await resize(VIEW);
  return !!frame;
};

// The account's menu, its public keys, and an account another device
// exported, read on Add wallet, From another device, and added.
const shareDialogs = async () => {
  const t = JSON.stringify(WALLETS);
  await resize(VIEW);
  const opened = await run(`
    const t = ${t};
    window.scrollTo(0, 0);
    const account = document.querySelector(t.account);
    if (!account) return 'no account on the list';
    account.querySelector(t.accountHead + ' [aria-label="' + t.menu + '"]').click();
    if (!await until(() => document.querySelector('.pane-menu-list button'), 3000)) return 'no menu';
    await w(400);
    return 'ok';
  `);
  if (opened !== "ok") {
    console.error(`share: ${opened}`);
    return;
  }
  await shotPage(join(out, "share-menu.png"));
  const exported = await run(`
    const t = ${t};
    const item = [...document.querySelectorAll('.pane-menu-list button')].find((b) => b.innerText.trim() === t.exportKeys && visible(b));
    if (!item) { document.body.click(); return 'no ' + t.exportKeys + ' in the menu'; }
    item.click();
    if (!await until(() => modal()?.querySelector('.qr-svg, .error'), 10000)) return 'no export dialog';
    await w(800);
    return modal().querySelector('.error')?.innerText ?? 'ok';
  `);
  console.log(`share: export: ${exported}`);
  if (exported !== "ok") return;
  await shotPage(join(out, "share-export.png"));
  await phoneShot(".modal-backdrop", "share-export-phone.png");
  const read = await run(`
    const t = ${t};
    button(t.close, modal())?.click();
    await until(() => !modal());
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.fromDevice, dialog.querySelector('.segmented') ?? dialog)?.click();
    const text = await until(() => field(t.pasted, dialog)?.querySelector('textarea'));
    if (!text) return 'no ' + t.pasted + ' field: ' + buttons();
    type(text, ${JSON.stringify(SHARED_ACCOUNT)});
    await w(200);
    button(t.read, dialog).click();
    if (!await until(() => button(t.addAccount, dialog), 5000)) return 'not read: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(600);
    // The keys it lists, with Add to this device under them.
    button(t.addAccount, dialog).scrollIntoView({ block: 'end' });
    await w(400);
    return 'ok';
  `);
  console.log(`share: import: ${read}`);
  if (read !== "ok") return;
  await shotPage(join(out, "share-import.png"));
  await phoneShot(WALLETS.dialog, "share-import-phone.png");
  const added = await run(`
    const t = ${t};
    const dialog = document.querySelector(t.dialog);
    button(t.addAccount, dialog).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1500);
    if (![...document.querySelectorAll(t.account)].some((a) => a.innerText.includes('Savings'))) return 'no Savings on the list';
    // Accounts only, so the new one is in the shot.
    button(t.seedChip)?.click();
    await w(600);
    return 'ok';
  `);
  console.log(`share: added: ${added}`);
  if (added !== "ok") return;
  const height = await evaluate(`Math.min(3000, Math.max(900, document.querySelector('section.page')?.scrollHeight + 120 || 0))`);
  await resize({ width: VIEW.width, height });
  await evaluate(`(() => { window.scrollTo(0, 0); return 1; })()`);
  await sleep(500);
  await shotPage(join(out, "share-added.png"));
  await resize(VIEW);
  console.log("share: share-menu.png, share-export.png, share-export-phone.png, share-import.png, share-import-phone.png, share-added.png");
};

// ---- other-paths: a wallet of an account at a path of the person's own ----

// What the scenario reads in Add wallet and on the account's card, beside
// WALLETS. The pull requests that change them change this table.
const OTHER = {
  keepWords: "Keep these words with each wallet instead", // a checkbox's label
  pathField: "Derivation path", // its select, whose "custom" is a typed path
  customField: "Custom path", // field
  path: "m/44'/501'/0'/0'/3'",
  walletLabel: "Deep",
  saveOne: "Add selected",
  card: ".seed-other", // the Other paths card inside the account's
  title: "Other paths",
};

const otherPathsScreen = async () => {
  const t = JSON.stringify({ ...WALLETS, ...OTHER });
  const pre = `
    const t = ${t};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    const openSeed = async () => {
      button(t.add).click();
      const dialog = await until(() => document.querySelector(t.dialog));
      if (!dialog) return null;
      button(t.existing, dialog)?.click();
      await w(300);
      button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
      return await until(() => first(t.phrase, dialog)?.querySelector('textarea')) ? dialog : null;
    };
  `;
  const step = async (name, body) => {
    const got = await run(`${pre} ${body}`);
    if (got !== "ok") {
      console.error(`other-paths ${name}: ${got}`);
      stop(1);
    }
  };
  // The account of the public test phrase, numbers 0 and 1, as `wallets`.
  await step("account", `
    const nav = [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === t.nav);
    nav?.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    const dialog = await openSeed();
    if (!dialog) return 'no seed form: ' + buttons();
    type(first(t.label, dialog).querySelector('input'), 'Seed');
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 2 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    if (!boxes[1].checked) boxes[1].click();
    await w(300);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    return await until(() => !document.querySelector(t.dialog), 30000) ? 'ok' : 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
  `);
  // The same words, kept with each wallet, at a path typed in.
  await step("typed path", `
    const dialog = await openSeed();
    if (!dialog) return 'no seed form: ' + buttons();
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    await w(300);
    const keep = [...dialog.querySelectorAll('label.check')].find((l) => l.innerText.trim() === t.keepWords)?.querySelector('input');
    if (!keep) return 'no ' + t.keepWords;
    if (!keep.checked) keep.click();
    const select = await until(() => field(t.pathField, dialog)?.querySelector('select'));
    if (!select) return 'no ' + t.pathField;
    select.value = 'custom';
    select.dispatchEvent(new Event('change', { bubbles: true }));
    const custom = await until(() => field(t.customField, dialog)?.querySelector('input'));
    if (!custom) return 'no ' + t.customField;
    type(custom, t.path);
    type(first(t.label, dialog).querySelector('input'), t.walletLabel);
    const row = await until(() => [...dialog.querySelectorAll('.derive-row')].find((r) => r.innerText.includes(t.path)));
    if (!row) return 'no row at ' + t.path;
    const box = row.querySelector('input[type=checkbox]');
    if (!box.checked) box.click();
    await w(800);
    const body = dialog.querySelector('.add-wallet-body');
    if (body) body.scrollTop = body.scrollHeight;
    await w(300);
    return 'ok';
  `);
  await shotPage(join(out, "other-paths-add.png"));
  await step("save", `
    const dialog = document.querySelector(t.dialog);
    button(t.saveOne, dialog).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1000);
    await until(() => !document.body.innerText.includes(t.reading), 120000);
    await w(500);
    return 'ok';
  `);
  const top = `(() => { window.scrollTo(0, 0); document.querySelector('section.page')?.scrollTo?.(0, 0); document.querySelector('main')?.scrollTo?.(0, 0); return 1; })()`;
  const tall = async () => {
    const height = await evaluate(`Math.min(3000, Math.max(900, document.querySelector('section.page')?.scrollHeight + 120 || 0))`);
    await resize({ width: VIEW.width, height });
    await evaluate(top);
    await sleep(500);
  };
  // The account's card, as it is in the window.
  const card = async (file) => {
    const rect = await evaluate(`(() => { const r = document.querySelector(${JSON.stringify(WALLETS.account)})?.getBoundingClientRect(); return r && { x: Math.max(0, Math.floor(r.x) - 8), y: Math.max(0, Math.floor(r.y) - 8), width: Math.ceil(r.width) + 16, height: Math.ceil(r.height) + 16 }; })()`);
    if (rect) writeFileSync(join(out, file), await capture(rect));
    else console.error(`other-paths: no account card for ${file}`);
  };
  // The account's card copied into a frame as wide as a phone, where the
  // phone's rules apply.
  const phone = async (file, width = PHONE_WIDTH) => {
    const frame = await run(`
      const page = document.querySelector('section.page');
      if (!page) return null;
      const head = [...document.querySelectorAll('link[rel=stylesheet], style')].map((e) => e.outerHTML).join('');
      const theme = document.documentElement.getAttribute('data-theme');
      const f = document.createElement('iframe');
      f.id = 'drive-phone';
      f.style.cssText = 'position:fixed;left:0;top:0;width:${width}px;height:2400px;border:0;z-index:99999;background:var(--bg)';
      document.body.appendChild(f);
      const doc = await until(() => f.contentDocument, 5000);
      if (!doc) return null;
      doc.open();
      doc.write('<!doctype html><html' + (theme ? ' data-theme="' + theme + '"' : '') + '><head><meta name="viewport" content="width=device-width">' + head + '</head><body><div class="app"><main class="main">' + page.outerHTML + '</main></div></body></html>');
      doc.close();
      if (!await until(() => f.contentDocument?.querySelector('section.page'), 5000)) return null;
      // Only the account's card, under the page's header.
      for (const li of f.contentDocument.querySelectorAll('.wallet-list > li')) {
        if (!li.matches(${JSON.stringify(WALLETS.account)})) li.remove();
      }
      await w(1200);
      const h = Math.min(2400, f.contentDocument.querySelector('section.page').scrollHeight + 32);
      f.style.height = h + 'px';
      await w(300);
      return { x: 0, y: 0, width: ${width}, height: h };
    `);
    if (frame) {
      await resize({ width: VIEW.width, height: Math.max(VIEW.height, frame.height) });
      await sleep(500);
      writeFileSync(join(out, file), await capture(frame));
    } else console.error(`other-paths: no ${file}`);
    await evaluate(`(() => { document.getElementById('drive-phone')?.remove(); return 1; })()`);
  };
  await tall();
  await shotPage(join(out, "other-paths.png"));
  await card("other-paths-card.png");
  await phone("other-paths-phone.png");
  await phone("other-paths-phone-360.png", PHONE_NARROW);
  // Other paths folded to its header. A build without the card says so.
  const folded = await run(`
    const t = ${t};
    const fold = document.querySelector(t.account + ' ' + t.card + ' ' + t.fold);
    if (!fold) return 'no ' + t.title + ' card';
    fold.click();
    if (!await until(() => fold.getAttribute('aria-expanded') === 'false')) return 'not folded';
    await w(300);
    return 'ok';
  `);
  console.log(`other-paths: folded: ${folded}`);
  if (folded === "ok") {
    await tall();
    await card("other-paths-folded.png");
    await phone("other-paths-folded-phone.png");
    await phone("other-paths-folded-phone-360.png", PHONE_NARROW);
    await run(`const t = ${t}; document.querySelector(t.account + ' ' + t.card + ' ' + t.fold)?.click(); await w(300); return 1;`);
  }
  await resize(VIEW);
  console.log("other-paths: other-paths-add.png, other-paths.png, other-paths-card.png, other-paths-phone.png, other-paths-phone-360.png, other-paths-folded.png, other-paths-folded-phone.png, other-paths-folded-phone-360.png");
};

// ---- sub-accounts: one named as it is added, and an empty one removed ----

// What the scenario reads on the account's card, beside WALLETS. The pull
// requests that change them change this table.
const SUBS = {
  addTitle: "Add sub-account", // the dialog's heading, then its number
  name: "Payroll",
  remove: "Remove", // last in a sub-account's menu
  confirm: "Remove", // the confirmation's button
  unnamed: "Sub-account",
};

const subAccountsScreen = async () => {
  const t = JSON.stringify({ ...WALLETS, ...SUBS });
  const pre = `
    const t = ${t};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    const account = () => document.querySelector(t.account);
    // A sub-account by its number, or once it is named (D31), by its name.
    const sub = (n, name) => account()?.querySelector('[aria-label="Sub-account ' + n + '"]') ?? (name ? account()?.querySelector('[aria-label="Sub-account ' + name + '"]') : null);
    const numbers = () => [...account().querySelectorAll(t.sub)].map((s) => s.getAttribute('aria-label').replace('Sub-account ', '')).join(',');
    const menu = (head) => head.querySelector('[aria-label="' + t.menu + '"]');
    const item = (text) => [...document.querySelectorAll('.pane-menu-list button, .more-item')].find((b) => b.innerText.trim() === text && visible(b));
    const closeMenu = async () => { document.querySelector('.pane-menu-backdrop')?.click(); await w(300); };
    const escape = (el) => el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true }));
    const openAdd = async () => {
      menu(account().querySelector(t.accountHead)).click();
      await w(300);
      const add = item(t.addSub);
      if (!add) return null;
      add.click();
      return await until(() => modal()?.querySelector('h3')?.innerText.startsWith(t.addTitle) && modal(), 5000);
    };
  `;
  const step = async (name, body) => {
    const got = await run(`${pre} ${body}`);
    console.log(`sub-accounts ${name}: ${got}`);
    if (!String(got).startsWith("ok")) stop(1);
  };
  // A clip of what `selector` matches, with a margin.
  const clip = async (selector, file) => {
    const rect = await evaluate(`(() => { const r = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect(); return r && { x: Math.max(0, Math.floor(r.x) - 8), y: Math.max(0, Math.floor(r.y) - 8), width: Math.ceil(r.width) + 16, height: Math.ceil(r.height) + 16 }; })()`);
    if (rect) writeFileSync(join(out, file), await capture(rect));
    else console.error(`sub-accounts: nothing at ${selector} for ${file}`);
  };
  // The account's card alone, in a frame as wide as a phone, under the
  // page's header, where the phone's rules apply.
  const phoneCard = async (file) => {
    const frame = await run(`
      const page = document.querySelector('section.page');
      if (!page) return null;
      const head = [...document.querySelectorAll('link[rel=stylesheet], style')].map((e) => e.outerHTML).join('');
      const theme = document.documentElement.getAttribute('data-theme');
      const f = document.createElement('iframe');
      f.id = 'drive-phone';
      f.style.cssText = 'position:fixed;left:0;top:0;width:${PHONE_WIDTH}px;height:1600px;border:0;z-index:99999;background:var(--bg)';
      document.body.appendChild(f);
      const doc = await until(() => f.contentDocument, 5000);
      if (!doc) return null;
      doc.open();
      doc.write('<!doctype html><html' + (theme ? ' data-theme="' + theme + '"' : '') + '><head><meta name="viewport" content="width=device-width">' + head + '</head><body><div class="app phone"><main class="main">' + page.outerHTML + '</main></div></body></html>');
      doc.close();
      if (!await until(() => f.contentDocument?.querySelector('section.page'), 5000)) return null;
      for (const li of f.contentDocument.querySelectorAll('.wallet-list > li')) {
        if (!li.matches(${JSON.stringify(WALLETS.account)})) li.remove();
      }
      await w(1200);
      const card = f.contentDocument.querySelector(${JSON.stringify(WALLETS.account)});
      if (!card) return null;
      const h = Math.min(1600, Math.ceil(card.getBoundingClientRect().bottom) + 16);
      f.style.height = h + 'px';
      await w(300);
      return { x: 0, y: 0, width: ${PHONE_WIDTH}, height: h };
    `);
    if (frame) {
      await resize({ width: VIEW.width, height: Math.max(VIEW.height, frame.height) });
      await sleep(500);
      writeFileSync(join(out, file), await capture(frame));
    } else console.error(`sub-accounts: no ${file}`);
    await evaluate(`(() => { document.getElementById('drive-phone')?.remove(); return 1; })()`);
    await resize(VIEW);
  };
  await resize(VIEW);
  // The account of the public test phrase, numbers 0 and 1, as `wallets`.
  await step("account", `
    const nav = [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === t.nav);
    nav?.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no seed form';
    type(first(t.label, dialog).querySelector('input'), 'Seed');
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 2 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    if (!boxes[1].checked) boxes[1].click();
    await w(300);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open';
    await w(1000);
    await until(() => !document.body.innerText.includes(t.reading), 120000);
    await w(500);
    return 'ok: numbers ' + numbers() + '; header reads "' + account().querySelector(t.accountHead).innerText.replace(/\\s+/g, ' ').trim() + '"';
  `);
  await clip(`${WALLETS.account} ${WALLETS.accountHead}`, "sub-accounts-head.png");
  await phoneCard("sub-accounts-head-phone.png");
  // Escape leaves the dialog with nothing added.
  await step("escape", `
    const before = numbers();
    const dialog = await openAdd();
    if (!dialog) return 'no add dialog';
    const input = dialog.querySelector('input[type=text]');
    await w(300);
    const focused = document.activeElement === input;
    type(input, 'Gone');
    escape(input);
    if (!await until(() => !modal(), 3000)) return 'Escape left it open';
    await w(500);
    return numbers() === before ? 'ok: focus in the field: ' + focused : 'added on Escape: ' + numbers();
  `);
  // Named through the dialog, added with Enter.
  await step("named", `
    const dialog = await openAdd();
    if (!dialog) return 'no add dialog';
    const title = dialog.querySelector('h3').innerText;
    const input = dialog.querySelector('input[type=text]');
    await w(300);
    type(input, t.name);
    await w(200);
    return 'ok: ' + title + ' | ' + buttons();
  `);
  await shotPage(join(out, "sub-accounts-add.png"));
  await phoneShot(".modal-backdrop", "sub-accounts-add-phone.png");
  await step("named added", `
    modal().querySelector('form').requestSubmit();
    if (!await until(() => !modal(), 30000)) return 'dialog stayed open: ' + (modal()?.querySelector('.error')?.innerText ?? '');
    if (!await until(() => sub(2, t.name)?.querySelector(t.subHead).innerText.includes(t.name), 10000)) return 'no sub-account 2 named ' + t.name;
    return 'ok: numbers ' + numbers();
  `);
  // With its name left empty.
  await step("unnamed", `
    const dialog = await openAdd();
    if (!dialog) return 'no add dialog';
    const title = dialog.querySelector('h3').innerText;
    await w(300);
    button('Add', dialog).click();
    if (!await until(() => !modal(), 30000)) return 'dialog stayed open: ' + (modal()?.querySelector('.error')?.innerText ?? '');
    if (!await until(() => sub(3)?.querySelector(t.subHead).innerText.includes(t.unnamed), 10000)) return 'no unnamed sub-account 3';
    await until(() => !document.body.innerText.includes(t.reading), 120000);
    await w(500);
    return 'ok: ' + title + '; numbers ' + numbers();
  `);
  // Sub-account 2's menu, with Remove last.
  await step("menu", `
    sub(2, t.name).scrollIntoView({ block: 'center' });
    menu(sub(2, t.name).querySelector(t.subHead)).click();
    await w(400);
    const remove = item(t.remove);
    if (!remove) return 'no ' + t.remove + ': ' + buttons();
    return 'ok: enabled ' + !remove.disabled + ', title "' + remove.title + '"';
  `);
  await shotPage(join(out, "sub-accounts-menu.png"));
  await step("confirm", `
    item(t.remove).click();
    if (!await until(() => modal() && button(t.confirm, modal()), 5000)) return 'no confirmation';
    await w(300);
    return 'ok: ' + modal().innerText.replace(/\\s+/g, ' ').trim();
  `);
  await shotPage(join(out, "sub-accounts-remove.png"));
  await step("removed", `
    button(t.confirm, modal()).click();
    if (!await until(() => !modal() && !sub(2, t.name), 5000)) return 'not removed: ' + (modal()?.querySelector('.error')?.innerText ?? '');
    await w(300);
    return 'ok: numbers ' + numbers();
  `);
  // Sub-account 1 has its Ed25519 wallet: Remove is there, disabled.
  await step("with a wallet", `
    sub(1).scrollIntoView({ block: 'center' });
    menu(sub(1).querySelector(t.subHead)).click();
    await w(400);
    const remove = item(t.remove);
    if (!remove) return 'no ' + t.remove + ': ' + buttons();
    return remove.disabled ? 'ok: disabled, title "' + remove.title + '"' : 'Remove is enabled';
  `);
  await shotPage(join(out, "sub-accounts-menu-disabled.png"));
  // The next one added is number 2 again, the lowest free.
  await step("next", `
    await closeMenu();
    const dialog = await openAdd();
    if (!dialog) return 'no add dialog';
    const title = dialog.querySelector('h3').innerText;
    escape(dialog.querySelector('input[type=text]'));
    await until(() => !modal(), 3000);
    window.scrollTo(0, 0);
    await w(300);
    return title === t.addTitle + ' 2' ? 'ok: ' + title : 'next is ' + title;
  `);
  await clip(WALLETS.account, "sub-accounts-after.png");
  // The account's own Remove, which shows its phrase's mark, then Cancel.
  await step("account remove", `
    menu(account().querySelector(t.accountHead)).click();
    await w(300);
    item(t.remove)?.click();
    if (!await until(() => modal()?.querySelector('h3')?.innerText.startsWith('Remove'), 5000)) return 'no remove dialog';
    await w(300);
    return 'ok: ' + modal().innerText.replace(/\\s+/g, ' ').trim();
  `);
  await shotPage(join(out, "sub-accounts-remove-account.png"));
  await run(`button('Cancel', modal())?.click(); await w(300); return 1;`);
  await resize(VIEW);
  console.log("sub-accounts: sub-accounts-head.png, sub-accounts-head-phone.png, sub-accounts-add.png, sub-accounts-add-phone.png, sub-accounts-menu.png, sub-accounts-remove.png, sub-accounts-menu-disabled.png, sub-accounts-after.png, sub-accounts-remove-account.png");
};

// ---- rename: an account and a sub-account renamed, and where their wallets' names show ----

// What the scenario reads and types. The pull requests that change them
// change this table.
const RENAME = {
  accountName: "first seed", // the account's name as it is added
  renamed: "Treasury", // and once renamed
  subLabel: "Payroll", // sub-account 1's name
  rename: "Rename", // in an account's menu
  book: "Address Book", // the sidebar's button
  bookList: ".ab-list",
  settings: "Settings of ", // a wallet's gear, by its accessible name, then its name
  settingsDialog: ".wallet-dialog-modal",
  picker: ".wallet-switch select",
};

const renameScreen = async () => {
  const t = JSON.stringify({ ...WALLETS, ...RENAME });
  const pre = `
    const t = ${t};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    const account = () => document.querySelector(t.account);
    const sub = () => account()?.querySelector(t.sub);
    const menu = (head) => head.querySelector('[aria-label="' + t.menu + '"]');
    const item = (text) => [...document.querySelectorAll('.pane-menu-list button, .more-item')].find((b) => b.innerText.trim() === text && visible(b));
    const nav = (name) => [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === name);
    // Every name a wallet's gear says, in the order of the page.
    const names = (root) => [...(root ?? document).querySelectorAll('[aria-label^="' + t.settings + '"]')].map((b) => b.getAttribute('aria-label').slice(t.settings.length));
    // Type \`text\` in the open name dialog, and save it.
    const name = async (text) => {
      const input = await until(() => modal()?.querySelector('input[type=text]'));
      if (!input) return false;
      // The field takes the current name as it opens: type after that.
      await w(500);
      type(input, text);
      await w(200);
      button(t.nameSave, modal()).click();
      return !!await until(() => !modal(), 10000);
    };
  `;
  const step = async (label, body) => {
    const got = await run(`${pre} ${body}`);
    console.log(`rename ${label}: ${got}`);
    if (!String(got).startsWith("ok")) stop(1);
  };
  await resize(VIEW);
  // The account of the public test phrase, numbers 0 and 1, each with its
  // Ed25519 wallet under its default name.
  await step("account", `
    nav(t.nav)?.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no seed form';
    type(first(t.label, dialog).querySelector('input'), t.accountName);
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 2 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    if (!boxes[1].checked) boxes[1].click();
    await w(300);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open';
    await w(1000);
    await until(() => !document.body.innerText.includes(t.reading), 120000);
    await w(500);
    return 'ok: ' + names(account()).join(' | ');
  `);
  // The account renamed, then sub-account 1 named.
  await step("renamed", `
    menu(account().querySelector(t.accountHead)).click();
    await w(300);
    item(t.rename)?.click();
    if (!await name(t.renamed)) return 'not renamed: ' + (modal()?.querySelector('.error')?.innerText ?? buttons());
    if (!await until(() => account().querySelector(t.accountHead).innerText.includes(t.renamed))) return 'the header does not say ' + t.renamed;
    if (!sub()) return 'no sub-account';
    menu(sub().querySelector(t.subHead)).click();
    await w(300);
    item(t.nameSub)?.click();
    if (!await name(t.subLabel)) return 'not named: ' + (modal()?.querySelector('.error')?.innerText ?? buttons());
    if (!await until(() => sub().querySelector(t.subHead).innerText.includes(t.subLabel))) return 'the sub-account is not named';
    await w(500);
    window.scrollTo(0, 0);
    return 'ok: ' + names(account()).join(' | ');
  `);
  await shotPage(join(out, "rename-wallets.png"));
  // A wallet's Settings: its title is its name.
  await step("settings", `
    const gear = sub()?.querySelector('[aria-label^="' + t.settings + '"]') ?? account().querySelector('[aria-label^="' + t.settings + '"]');
    if (!gear) return 'no Settings on the account: ' + buttons();
    gear.scrollIntoView({ block: 'center' });
    gear.click();
    const dialog = await until(() => document.querySelector(t.settingsDialog));
    if (!dialog) return 'no Settings dialog';
    await w(500);
    return 'ok: ' + (dialog.querySelector('h2, h3')?.innerText ?? '').trim();
  `);
  {
    const r = await evaluate(`(() => { const b = document.querySelector(${JSON.stringify(RENAME.settingsDialog)})?.getBoundingClientRect(); return b && { x: Math.max(0, Math.floor(b.x) - 8), y: Math.max(0, Math.floor(b.y) - 8), width: Math.ceil(b.width) + 16, height: Math.ceil(b.height) + 16 }; })()`);
    if (r) writeFileSync(join(out, "rename-settings.png"), await capture(r));
    else console.error("rename: no Settings dialog to shoot");
  }
  await run(`button('Cancel', document.querySelector(${JSON.stringify(RENAME.settingsDialog)}))?.click(); await w(300); document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await w(300); return 1;`);
  // The wallet picker, opened: a list box of its options.
  {
    const r = await run(`
      const t = ${t};
      window.scrollTo(0, 0);
      const select = document.querySelector(t.picker);
      if (!select) return null;
      select.setAttribute('size', String(Math.max(2, select.options.length)));
      select.style.maxWidth = 'none';
      await w(400);
      const b = select.getBoundingClientRect();
      return { x: b.x, y: b.y, w: b.width, h: b.height, options: [...select.options].map((o) => o.text).join(' | ') };
    `);
    if (r) {
      console.log(`rename picker: ${r.options}`);
      writeFileSync(join(out, "rename-picker.png"), await capture({ x: Math.max(0, r.x - 160), y: Math.max(0, r.y - 12), width: r.w + 320, height: r.h + 24 }));
      await run(`const s = document.querySelector(${JSON.stringify(RENAME.picker)}); s.removeAttribute('size'); s.style.maxWidth = ''; return 1;`);
    } else console.error("rename: no wallet picker");
  }
  // The address book.
  await step("book", `
    nav(t.book)?.click();
    const list = await until(() => document.querySelector(t.bookList), 10000);
    if (!list) return 'no address book';
    await w(800);
    const rows = [...list.querySelectorAll('li')].map((li) => li.innerText.replace(/\\s+/g, ' ').trim()).filter((r) => r.includes(t.accountName) || r.includes(t.renamed) || r.includes(t.subLabel));
    return 'ok: ' + rows.join(' || ');
  `);
  await shotPage(join(out, "rename-book.png"));
  await run(`[...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === ${JSON.stringify(WALLETS.nav)})?.click(); await w(300); return 1;`);
  console.log("rename: rename-wallets.png, rename-settings.png, rename-picker.png, rename-book.png");
};

// ---- offered: a wallet's Offer tick, the wallet picker and a connect request ----

// What the scenario reads. The pull requests that change them change this.
const OFFERED = {
  spare: "Spare", // the second wallet, added from a private key
  spareSeed: Buffer.alloc(32, 2).toString("hex"), // a throwaway key. Never fund it
  main: "Main", // the wallet added first, which the app acts as
  settings: "Settings of ", // a row's gear, by its accessible name, then the label
  dialog: ".wallet-dialog-modal",
  tick: "Offer in the wallet picker and to sites",
  save: "Save",
  picker: ".wallet-switch select",
  request: ".modal.request",
};

const offeredScreen = async () => {
  const t = JSON.stringify(OFFERED);
  await resize(VIEW);
  const added = await run(`
    const t = ${t};
    button('Add wallet').click();
    if (!await until(() => modal())) return 'no Add wallet dialog';
    await w(500);
    button('Private key', modal())?.click();
    if (!await until(() => field('Label', modal()))) return 'no Label field';
    await w(300);
    type(field('Label', modal()).querySelector('input'), t.spare);
    type(field('Private key', modal()).querySelector('textarea'), t.spareSeed);
    await w(300);
    button('Save wallet', modal()).click();
    return await until(() => document.querySelector('[aria-label="' + t.settings + t.spare + '"]')) ? 'ok' : 'no Settings of ' + t.spare + ': ' + buttons();
  `);
  if (added !== "ok") {
    console.error(`offered: ${added}`);
    stop(1);
  }
  // Open a wallet's Settings, and with `on` set the tick and save.
  const settings = (label, on) => run(`
    const t = ${t};
    document.querySelector('[aria-label="' + t.settings + ${JSON.stringify(label)} + '"]')?.click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no Settings dialog: ' + buttons();
    const tick = [...dialog.querySelectorAll('label.check')].find((l) => l.innerText.trim() === t.tick)?.querySelector('input');
    if (!tick) return 'no tick in ' + dialog.innerText;
    ${on === undefined ? "" : `if (tick.checked !== ${on}) { tick.click(); await w(300); button(t.save, dialog).click(); if (!await until(() => !document.querySelector(t.dialog))) return 'not saved: ' + dialog.innerText; }`}
    return tick.checked ? 'on' : 'off';
  `);
  const closeDialog = () => run(`button('Cancel', document.querySelector(${JSON.stringify(OFFERED.dialog)}))?.click(); await w(300); return 1;`);
  // The picker, opened: a list box of its options, as its menu shows them.
  const shootPicker = async (file) => {
    const r = await run(`
      const t = ${t};
      window.scrollTo(0, 0);
      const select = document.querySelector(t.picker);
      if (!select) return null;
      select.setAttribute('size', String(Math.max(2, select.options.length)));
      select.style.maxWidth = 'none';
      await w(400);
      const b = select.getBoundingClientRect();
      return { x: b.x, y: b.y, w: b.width, h: b.height, options: [...select.options].map((o) => o.text + (o.disabled ? ' (disabled)' : '') + (o.selected ? ' (selected)' : '')).join(' | ') };
    `);
    if (!r) {
      console.error(`offered: no picker for ${file}`);
      return;
    }
    console.log(`offered: picker: ${r.options}`);
    writeFileSync(join(out, file), await capture({ x: Math.max(0, r.x - 160), y: Math.max(0, r.y - 12), width: r.w + 320, height: r.h + 24 }));
    await run(`const s = document.querySelector(${JSON.stringify(OFFERED.picker)}); s.removeAttribute('size'); s.style.maxWidth = ''; return 1;`);
  };
  // A first connect request from a site of its own, shot and rejected.
  let asked = 0;
  const shootRequest = async (file) => {
    const id = `offered-${++asked}`;
    frame({
      v: 1, id, origin: `https://offered-${asked}.example`, method: "connect",
      expiresAt: Math.floor(Date.now() / 1000) + 600, params: {},
    });
    const listed = await run(`
      const t = ${t};
      const m = await until(() => document.querySelector(t.request));
      if (!m) return null;
      await w(800);
      return [...m.querySelectorAll('.request-body label.check')].map((l) => l.innerText.trim().replace(/\\s+/g, ' ') + (l.querySelector('input')?.checked ? ' [ticked]' : '')).join(' | ') + ' // ' + [...m.querySelectorAll('.request-body .warn, .request-body .hint')].map((p) => p.innerText.trim()).join(' / ');
    `);
    if (listed === null) {
      console.error(`offered: no request modal for ${file}`);
      return;
    }
    console.log(`offered: request: ${listed}`);
    // As `shotModal` does, which is defined after this runs.
    const r = await evaluate(`(() => { const m = document.querySelector(${JSON.stringify(OFFERED.request)}); m.scrollTop = 0; const b = m.getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height }; })()`);
    writeFileSync(join(out, file), await capture({ x: r.x - 8, y: r.y - 8, width: r.w + 16, height: r.h + 16 }));
    await run(`button('Reject', document.querySelector(${JSON.stringify(OFFERED.request)}))?.click(); await w(800); return 1;`);
    const reply = await replyTo(id, 5000);
    if (reply?.error?.code !== "rejected") console.log(`offered: reply ${JSON.stringify(reply)}`);
  };
  const shootAll = async (stage) => {
    console.log(`offered: ${stage}: Spare is ${await settings(OFFERED.spare)}`);
    await phoneShot(OFFERED.dialog, `offered-settings-${stage}.png`);
    await closeDialog();
    await shootPicker(`offered-picker-${stage}.png`);
    await shootRequest(`offered-request-${stage}.png`);
  };
  await shootAll("before");
  console.log(`offered: turn Spare off: ${await settings(OFFERED.spare, false)}`);
  // Its row on Wallets, with its note.
  await run(`window.scrollTo(0, 0); await w(300); return 1;`);
  await shotPage(join(out, "offered-wallets-after.png"));
  await shootAll("after");
  console.log(`offered: turn Main off: ${await settings(OFFERED.main, false)}`);
  await shootPicker("offered-picker-none.png");
  await shootRequest("offered-request-none.png");
  // Both offered again, for what runs after.
  await settings(OFFERED.main, true);
  await settings(OFFERED.spare, true);
  console.log("offered: offered-wallets-after.png, offered-settings-before.png, offered-picker-before.png, offered-request-before.png, offered-settings-after.png, offered-picker-after.png, offered-request-after.png, offered-picker-none.png, offered-request-none.png");
};

// ---- fee-refill: a fee payer refilled by the wallet it pays for (D29) ----

// What the scenario reads, beside WALLETS and VECTOR. The pull requests that
// change them change this table.
const REFILL = {
  ed25519: "Ed25519", // the account's key's chip
  tick: ".fee-refill input[type=checkbox]",
  saveSettings: "Save",
  createNonce: "Create nonce account", // in the signer's Settings
  send: "Send", // a row's
  to: "To",
  amount: "Amount",
  review: "Review and Sign",
  reviewed: "Signatures", // a heading of Review and Sign, once it is built
  refill: ".ix-refill", // the line over the refill
};

const feeRefillScreen = async () => {
  const t = JSON.stringify({ ...VECTOR, ...WALLETS, ...REFILL, settingsOf: undefined });
  const pre = `
    const t = ${t};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    const account = () => document.querySelector(t.account);
    const own = (row) => [...(row?.querySelectorAll('button') ?? [])].filter((b) => b.closest(t.row) === row);
    // A wallet's line by its first chip, which may go by several names.
    const rowOf = (chip) => [...(account()?.querySelectorAll(t.row) ?? [])].find((r) => [].concat(chip).includes(r.querySelector(t.rowKind)?.innerText.trim()));
    const addressOf = (chip) => rowOf(chip)?.querySelector('.addr-full code')?.innerText.trim();
    const nav = (name) => [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === name);
  `;
  const step = async (name, body, fatal = true) => {
    const got = await run(`${pre} ${body}`);
    console.log(`fee-refill ${name}: ${got}`);
    if (!String(got).startsWith("ok")) {
      await shotPage(join(out, `fee-refill-failed-${name}.png`));
      if (fatal) stop(1);
    }
    return String(got).startsWith("ok");
  };
  const clip = async (selector, file) => {
    const rect = await evaluate(`(() => { const r = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect(); return r && { x: Math.max(0, Math.floor(r.x) - 8), y: Math.max(0, Math.floor(r.y) - 8), width: Math.ceil(r.width) + 16, height: Math.ceil(r.height) + 16 }; })()`);
    if (rect) writeFileSync(join(out, file), await capture(rect));
    else console.error(`fee-refill: nothing at ${selector} for ${file}`);
  };
  await resize(VIEW);
  // A validator on local ports, when given: the transfer then reaches Review.
  if (rpcUrl) {
    await step("rpc", `
      nav(t.settingsNav)?.click();
      const select = await until(() => [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === t.customRpc)));
      if (!select) return 'no cluster select';
      select.value = t.customRpc;
      select.dispatchEvent(new Event('change', { bubbles: true }));
      const url = await until(() => field(t.rpcUrl)?.querySelector('input'));
      if (!url) return 'no ' + t.rpcUrl + ' field';
      type(url, ${JSON.stringify(rpcUrl ?? "")});
      await w(300);
      button(t.useRpc)?.click();
      await w(2000);
      return 'ok';
    `);
  }
  // The account of the public test phrase, number 0: its Ed25519 key.
  await step("account", `
    nav(t.nav)?.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no seed form';
    type(first(t.label, dialog).querySelector('input'), 'Seed');
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 1 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    await w(300);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open';
    await w(1000);
    await until(() => !document.body.innerText.includes(t.reading), 120000);
    return rowOf(t.ed25519) ? 'ok' : 'no ' + t.ed25519 + ' row';
  `);
  // Its programmatic signer, from the account's +, which its key pays for.
  await step("signer", `
    const plus = account().querySelector(t.accountHead + ' ' + t.plus);
    plus?.click();
    const kind = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => t.signer.includes(k.querySelector(t.kindName)?.innerText.trim()) && !k.disabled));
    if (!kind) return 'no ' + t.signer[0] + ' in the + menu';
    kind.click();
    if (!await until(() => rowOf(t.signer), 30000)) return 'not added';
    // The dialog that asks to create its nonce account (D30): Not now. It is
    // created from the signer's Settings below, once the key is funded.
    await notNowInit();
    await w(1500);
    return 'ok';
  `);
  await clip(WALLETS.account, "fee-refill-account.png");
  // The Ed25519 wallet's Settings, with the tick off, then on, then saved.
  const ticked = await step("settings", `
    const gear = await until(() => own(rowOf(t.ed25519)).find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Settings of') && visible(b)), 5000);
    if (!gear) return 'no Settings on the ' + t.ed25519 + ' row: ' + own(rowOf(t.ed25519)).map((b) => b.getAttribute('aria-label') ?? b.innerText.trim()).join(' | ');
    gear.click();
    if (!await until(() => document.querySelector('.wallet-dialog'))) return 'no dialog';
    await w(800);
    return document.querySelector(t.tick) ? 'ok' : 'no tick: ' + document.querySelector('.wallet-dialog').innerText.replace(/\\s+/g, ' ');
  `, false);
  if (ticked) {
    await shotPage(join(out, "fee-refill-settings-off.png"));
    await step("tick", `document.querySelector(t.tick).click(); await w(500); return document.querySelector(t.tick).checked ? 'ok' : 'not ticked';`);
    await shotPage(join(out, "fee-refill-settings.png"));
    // The phone's copy is made from the page's HTML, which holds a box's
    // ticking only as an attribute.
    await evaluate(`(() => { document.querySelector(${JSON.stringify(REFILL.tick)})?.setAttribute('checked', ''); return 1; })()`);
    await phoneShot(".modal-backdrop", "fee-refill-settings-phone.png");
    await step("save", `
      button(t.saveSettings, document.querySelector('.wallet-dialog')).click();
      if (!await until(() => !document.querySelector('.wallet-dialog'))) return 'dialog stayed open: ' + (document.querySelector('.wallet-dialog .error')?.innerText ?? '');
      await w(500);
      const gear = own(rowOf(t.ed25519)).find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Settings of'));
      gear.click();
      if (!await until(() => document.querySelector(t.tick))) return 'no tick on opening again';
      const kept = document.querySelector(t.tick).checked;
      button(t.cancel, document.querySelector('.wallet-dialog'))?.click();
      await w(400);
      return kept ? 'ok: kept' : 'not kept';
    `);
  }
  if (!rpcUrl) {
    console.log("fee-refill: Review not driven (no DRIVE_RPC: the signer has no nonce account and nothing is funded)");
    console.log("fee-refill: fee-refill-account.png, fee-refill-settings-off.png, fee-refill-settings.png, fee-refill-settings-phone.png");
    return;
  }
  const addresses = await run(`${pre} return { key: addressOf(t.ed25519), signer: addressOf(t.signer) };`);
  console.log(`fee-refill addresses: ${JSON.stringify(addresses)}`);
  if (!addresses?.key || !addresses?.signer) stop(1);
  if (!(await airdrop(addresses.key, 5)) || !(await airdrop(addresses.signer, 1))) {
    console.error(`fee-refill: no airdrop from ${rpcUrl}`);
    stop(1);
  }
  // The signer's nonce account, paid for by the key, signed and sent.
  await step("nonce", `
    nav(t.walletsNav)?.click();
    await w(1000);
    const gear = await until(() => own(rowOf(t.signer)).find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Settings of') && visible(b)));
    if (!gear) return 'no Settings on the signer';
    gear.click();
    const create = await until(() => document.querySelector('.wallet-dialog') && button(t.createNonce, document.querySelector('.wallet-dialog')), 20000);
    if (!create) return 'no ' + t.createNonce;
    create.click();
    if (!await until(() => !document.querySelector('.wallet-dialog'), 30000)) return 'dialog stayed open: ' + (document.querySelector('.wallet-dialog .error')?.innerText ?? '');
    await w(2000);
    return 'ok';
  `);
  const sent = await run(`
    const t = ${JSON.stringify(VECTOR)};
    const done = async () => {
      if (!await until(() => document.body.innerText.includes(t.landed) || document.body.innerText.includes('It did not land'), 60000)) return 'no outcome';
      if (!document.body.innerText.includes(t.landed)) return document.querySelector('.submit-progress')?.innerText ?? 'did not land';
      await w(1000);
      return 'ok';
    };
    for (let i = 0; i < 40; i++) {
      if (document.querySelector('.submit-progress')) return await done();
      const enabled = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.disabled && !b.closest('nav'));
      const submit = enabled.find((b) => b.innerText.trim() === t.submit);
      const sign = enabled.find((b) => /^Sign( transaction| authorization)?( and submit)?( \\(\\d+\\))?$/.test(b.innerText.trim()));
      (submit ?? sign)?.click();
      await w(1500);
    }
    return 'not sent: ' + buttons();
  `);
  console.log(`fee-refill nonce sent: ${sent}`);
  if (sent !== "ok") {
    await shotPage(join(out, "fee-refill-failed-nonce.png"));
    stop(1);
  }
  // Send from the signer to Main: Review and Sign rebuilds it, refill and all.
  await step("send", `
    nav(t.walletsNav)?.click();
    await w(1500);
    const send = await until(() => own(rowOf(t.signer)).find((b) => b.innerText.trim() === t.send && visible(b) && !b.disabled), 20000);
    if (!send) return 'no ' + t.send + ' on the signer: ' + own(rowOf(t.signer)).map((b) => b.innerText.trim()).join(' | ');
    send.click();
    const to = await until(() => modal() && field(t.to, modal())?.querySelector('input'), 20000);
    if (!to) return 'no ' + t.to + ' field';
    type(to, ${JSON.stringify(b58encode(payer))});
    await w(500);
    to.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    to.blur();
    await w(500);
    const amount = field(t.amount, modal())?.querySelector('input');
    type(amount, '0.01');
    await w(500);
    button(t.review, modal())?.click();
    if (!await until(() => document.body.innerText.includes(t.reviewed), 60000)) return 'not on Review: ' + (modal()?.querySelector('.error')?.innerText ?? buttons());
    await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
    await w(2500);
    return 'ok';
  `);
  // The nonce account's toast, out of the way.
  await evaluate(`(() => { for (const b of document.querySelectorAll('.toast-host button[aria-label="Dismiss"]')) b.click(); const s = document.querySelector('.scroll, main, section.page'); if (s) s.scrollTop = 0; return 1; })()`);
  await sleep(500);
  await shotPage(join(out, "fee-refill-review.png"));
  const shown = await run(`${pre} const r = document.querySelector(t.refill); if (!r) return 'no refill line'; r.closest('.ix-card')?.scrollIntoView({ block: 'center' }); await w(800); return 'ok: ' + r.innerText.replace(/\\s+/g, ' ');`);
  console.log(`fee-refill refill: ${shown}`);
  await shotPage(join(out, "fee-refill-review-refill.png"));
  console.log("fee-refill: fee-refill-account.png, fee-refill-settings-off.png, fee-refill-settings.png, fee-refill-settings-phone.png, fee-refill-review.png, fee-refill-review-refill.png");
};

// ---- init-ask: adding an account's EPS or Vector wallet asks to set it up (D30) ----

// What the scenario reads. The pull requests that change them change this table.
const INIT = {
  ...WALLETS,
  initAsk: ".modal.init-ask",
  name: "Init", // the account's name
  falcon: "Falcon-512", // a key added from the +, then its Vector wallet from its line
  xmss: "XMSS", // a key added from the +, then its Vector wallet from the dialog that follows
  mayo2: "MAYO-2", // the same, for the account whose rent the dialog says
  vectorEd: "Vector · Ed25519", // a Vector wallet added from the +, then initialized
  initialize: "Initialize",
  review: "Review and Sign", // the page's h2
};

const initAskScreen = async () => {
  const t = `const t = ${JSON.stringify(INIT)};`;
  const account = `const account = () => [...document.querySelectorAll(t.account)].find((a) => a.querySelector(t.accountHead)?.innerText.includes(t.name));`;
  // A build from before Vector was always offered turns it on in Settings.
  const on = await run(`
    ${t}
    [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === ${JSON.stringify(VECTOR.settingsNav)})?.click();
    const card = await until(() => [...document.querySelectorAll('.card')].find((c) => c.querySelector('h3')?.innerText.trim() === ${JSON.stringify(VECTOR.vectorCard)}), 3000);
    if (card) {
      button(${JSON.stringify(VECTOR.on)}, card)?.click();
      await w(500);
    }
    [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === t.nav)?.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    return 'ok';
  `);
  if (on !== "ok") {
    console.error(`init-ask: ${on}`);
    stop(1);
  }
  // An account of the public test phrase, its number 0 only. Never funded.
  const added = await run(`
    ${t}
    ${account}
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no phrase field';
    type(first(t.label, dialog).querySelector('input'), t.name);
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => dialog.querySelectorAll(t.derived).length && dialog.querySelectorAll(t.derived));
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    await w(300);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? '');
    if (!await until(() => account())) return 'no account ' + t.name;
    await w(1500);
    return 'ok';
  `);
  if (added !== "ok") {
    console.error(`init-ask: ${added}`);
    stop(1);
  }
  /** Pick `name` from the account's +, then wait for what follows it: the
   * key's dialog for a key, the setup dialog (or, on a build without it,
   * nothing) for a wallet. */
  const pick = (name, wait) => run(`
    ${t}
    ${account}
    const plus = account()?.querySelector(t.accountHead + ' ' + t.plus);
    if (!plus) return 'no + on the account';
    plus.scrollIntoView({ block: 'center' });
    plus.click();
    const item = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => ${JSON.stringify([].concat(name))}.includes(k.querySelector(t.kindName)?.innerText.trim())));
    if (!item || item.disabled) { document.querySelector('.pane-menu-backdrop')?.click(); return 'no ' + ${JSON.stringify([].concat(name)[0])} + ' in the +'; }
    item.click();
    return await until(() => document.querySelector(${JSON.stringify(wait)}), 60000) ? 'asked' : 'not asked: ' + (account().querySelector('.error')?.innerText ?? '');
  `);
  /** The setup dialog, or with none, the account's row named `row`. */
  const shoot = async (name, row) => {
    await resize(VIEW);
    await evaluate(`(() => { const t = ${JSON.stringify(INIT)}; if (document.querySelector(t.initAsk)) return 1; const r = [...document.querySelectorAll(t.account + ' ' + t.row)].find((r) => r.innerText.includes(${JSON.stringify(row)}) || (r.getAttribute('aria-label') ?? '').includes(${JSON.stringify(row)})); r?.scrollIntoView({ block: 'center' }); return 1; })()`);
    await sleep(600);
    await shotPage(join(out, `${name}.png`));
    if (windows || PHONE.width >= MIN_WINDOW_WIDTH) {
      await resize(PHONE);
      await sleep(600);
      await shotPage(join(out, `${name}-phone.png`));
    } else {
      await resize({ width: MIN_WINDOW_WIDTH, height: PHONE.height });
      await narrow(PHONE.width, PHONE.height);
      await sleep(600);
      writeFileSync(join(out, `${name}-phone.png`), await capture({ x: 0, y: 0, ...PHONE }));
      await narrow(null, null);
    }
    await resize(VIEW);
  };
  /** What the setup dialog says, in a line, then Not now. */
  const notNow = () => run(`
    ${t}
    const ask = await until(() => document.querySelector(t.initAsk), 20000);
    if (!ask) return 'no setup dialog';
    const said = ask.innerText.split('\\n').filter(Boolean).join(' / ');
    button(t.notNow, ask).click();
    if (!await until(() => !document.querySelector(t.initAsk))) return 'dialog stayed open';
    await w(500);
    return 'Not now on: ' + said;
  `);
  // 1. Its EPS, from the +: asked, then Not now.
  const eps = await pick(INIT.signer, INIT.initAsk);
  console.log(`init-ask: EPS: ${eps}`);
  await shoot("init-ask-eps", INIT.signer[0]);
  console.log(`init-ask: ${await notNow()}`);
  await shoot("init-ask-eps-not-now", INIT.signer[0]);
  // 2. A Falcon-512 key, Not now to its Vector wallet; then its wallet from
  // the key's line: asked to initialize it.
  console.log(`init-ask: ${INIT.falcon} key: ${await pick(INIT.falcon, INIT.ask)}`);
  const fromLine = await run(`
    ${t}
    ${account}
    const ask = document.querySelector(t.ask);
    if (!ask) return 'no key dialog';
    button(t.notNow, ask).click();
    if (!await until(() => !document.querySelector(t.ask))) return 'key dialog stayed open';
    const line = await until(() => [...account().querySelectorAll('.key-line')].find((l) => (l.getAttribute('aria-label') ?? '').startsWith(t.falcon)));
    if (!line) return 'no ' + t.falcon + ' key line';
    const add = button(t.addVector, line);
    if (!add) return 'no ' + t.addVector + ' on the line';
    add.click();
    return await until(() => document.querySelector(t.initAsk), 60000) ? 'asked' : 'not asked: ' + (account().querySelector('.error')?.innerText ?? '');
  `);
  console.log(`init-ask: Vector · ${INIT.falcon} from its line: ${fromLine}`);
  await shoot("init-ask-key-line", `Vector · ${INIT.falcon}`);
  console.log(`init-ask: ${await notNow()}`);
  // 3. An XMSS key, Add Vector wallet in the key's dialog: the setup dialog
  // follows once the wallet is added.
  console.log(`init-ask: ${INIT.xmss} key: ${await pick(INIT.xmss, INIT.ask)}`);
  const fromDialog = await run(`
    ${t}
    ${account}
    const ask = document.querySelector(t.ask);
    if (!ask) return 'no key dialog';
    button(t.addVector, ask).click();
    if (!await until(() => !document.querySelector(t.ask))) return 'key dialog stayed open';
    // An XMSS wallet is asked about first: another copy of the public
    // phrase may hold it, so Yes, or not sure.
    const next = await until(() => document.querySelector(t.initAsk) ? 'init' : document.querySelector(${JSON.stringify(RESTORED.ask)}) ? 'xmss' : null, 90000);
    if (next === 'xmss') {
      button(${JSON.stringify(RESTORED.yes)}, document.querySelector(${JSON.stringify(RESTORED.ask)})).click();
      return await until(() => document.querySelector(t.initAsk), 90000) ? 'asked after Yes' : 'not asked after Yes: ' + (account().querySelector('.error')?.innerText ?? '');
    }
    return next ? 'asked' : 'not asked: ' + (account().querySelector('.error')?.innerText ?? '');
  `);
  console.log(`init-ask: Vector · ${INIT.xmss} from the key's dialog: ${fromDialog}`);
  await shoot("init-ask-xmss", `Vector · ${INIT.xmss}`);
  console.log(`init-ask: ${await notNow()}`);
  // 3b. A MAYO-2 key and its Vector wallet, the same way: its account takes
  // six transactions, and the dialog says so with its rent, read from the
  // node, once it is.
  console.log(`init-ask: ${INIT.mayo2} key: ${await pick(INIT.mayo2, INIT.ask)}`);
  const mayo = await run(`
    ${t}
    const ask = document.querySelector(t.ask);
    if (!ask) return 'no key dialog';
    button(t.addVector, ask).click();
    if (!await until(() => !document.querySelector(t.ask))) return 'key dialog stayed open';
    const init = await until(() => document.querySelector(t.initAsk), 90000);
    if (!init) return 'not asked';
    // The rent comes from the node a moment after the dialog opens.
    await until(() => document.querySelector(t.initAsk)?.innerText.includes('rent,'), 20000);
    return 'asked: ' + document.querySelector(t.initAsk).innerText.replace(/\\s+/g, ' ');
  `);
  console.log(`init-ask: Vector · ${INIT.mayo2} from the key's dialog: ${mayo}`);
  await shoot("init-ask-mayo2", `Vector · ${INIT.mayo2}`);
  console.log(`init-ask: ${await notNow()}`);
  // 4. Vector · Ed25519 from the +: asked, and Initialize opens Review and
  // Sign with the transaction that creates its account. Nothing is signed.
  const vector = await pick(INIT.vectorEd, INIT.initAsk);
  console.log(`init-ask: ${INIT.vectorEd}: ${vector}`);
  await shoot("init-ask-vector", INIT.vectorEd);
  if (vector === "asked") {
    const landed = await run(`
      ${t}
      const ask = document.querySelector(t.initAsk);
      button(t.initialize, ask).click();
      const page = await until(() => [...document.querySelectorAll('h2')].find((h) => h.innerText.trim() === t.review && visible(h)), 30000);
      const left = document.querySelector(t.initAsk);
      if (!page) return 'not on ' + t.review + ': ' + (left?.querySelector('.error')?.innerText ?? buttons());
      await w(4000);
      return 'on ' + t.review + (left ? ' (the dialog is still open)' : '');
    `);
    console.log(`init-ask: ${INIT.initialize}: ${landed}`);
    await resize(VIEW);
    await shotPage(join(out, "init-ask-review.png"));
  }
  console.log("init-ask: init-ask-eps, init-ask-eps-not-now, init-ask-key-line, init-ask-xmss, init-ask-mayo2, init-ask-vector (each with -phone), init-ask-review");
};

// ---- xmss-restored: Rotate key for a restored XMSS wallet, online ----

// What the scenario reads on a restored XMSS wallet's row and Settings. The
// pull requests that change them change this table.
const RESTORED = {
  kind: "Vector · XMSS", // the + menu's item, and the end of the wallet's label
  note: "Restored from its recovery phrase", // its row's and its Settings' note
  rotate: "Rotate key", // the button, on its row and in its Settings
  // What the Sign screen holds once Rotate key opened the rotation there:
  // the verifier's instruction, then the advance.
  rotateRow: "Verify",
  // What a restored wallet's key refuses to sign until it has rotated.
  refused: "restored from its recovery phrase",
  moved: "The account moved to its next key", // the note once the row installs it
  // Once the rotation's move landed, the button in its Settings that sends
  // the transaction that gives the account its next key.
  finish: "Finish rotation",
  rotatingRow: "Key rotation part way", // the row's label while the account waits for its next key
  // The question asked before an account's XMSS wallet is added, on every
  // device, the one that made the words included, unless the chain shows
  // another copy, and its answers: restored, and fresh (left out when the
  // node did not answer). `vector-close` and `init-ask` answer it too.
  ask: ".modal.xmss-ask",
  yes: "Yes, or not sure",
  no: "No, only this device",
  // A second account typed in (the BIP-39 test vector PHRASE_2), whose XMSS
  // wallet is answered No, only this device.
  fresh: "Drive fresh",
};

const xmssRestoredScreen = async () => {
  const name = "xmss-restored";
  const nav = (screen) => `[...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === ${JSON.stringify(screen)})`;
  const must = async (what, said) => {
    if (said !== "ok") {
      console.error(`${name}: ${what}: ${said}`);
      await shotPage(join(out, `${name}-failed.png`));
      stop(1);
    }
  };
  // DRIVE_RPC as the cluster, as a person sets it. A build from before
  // Vector was always offered turns it on in Settings.
  await must("settings", await run(`
    const t = ${JSON.stringify(VECTOR)};
    ${nav(VECTOR.settingsNav)}.click();
    const card = await until(() => [...document.querySelectorAll('.card')].find((c) => c.querySelector('h3')?.innerText.trim() === t.vectorCard), 3000);
    if (card) {
      button(t.on, card).click();
      await w(500);
    }
    if (${JSON.stringify(rpcUrl ?? "")}) {
      const select = [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === t.customRpc));
      select.value = t.customRpc;
      select.dispatchEvent(new Event('change', { bubbles: true }));
      const url = await until(() => field(t.rpcUrl)?.querySelector('input'));
      if (!url) return 'no ' + t.rpcUrl + ' field';
      type(url, ${JSON.stringify(rpcUrl ?? "")});
      await w(300);
      button(t.useRpc)?.click();
      await w(2000);
    }
    return 'ok';
  `));
  /** Add the account `label` of `phrase` on Add wallet, as typed-in words.
   * Answers its Key's address. */
  const addAccount = (label, phrase) => run(`
    const t = ${JSON.stringify(WALLETS)};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    ${nav(VECTOR.walletsNav)}.click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no ' + t.phrase + ' field';
    type(first(t.label, dialog).querySelector('input'), ${JSON.stringify("@LABEL@")});
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify("@PHRASE@")});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 1 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    await w(300);
    const key = [...dialog.querySelectorAll('.derive-row code')].map((c) => c.innerText.trim()).find((s) => !s.startsWith('m/'));
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1000);
    return key;
  `.replace(JSON.stringify("@LABEL@"), JSON.stringify(label)).replace(JSON.stringify("@PHRASE@"), JSON.stringify(phrase)));
  /** Add the XMSS wallet of the account `label` from its +: its key first,
   * then its Vector wallet from the dialog that asks. Answers 'asked' when
   * the question before it is added is open, 'ok' once it is added. */
  const addXmss = (label) => run(`
    const t = ${JSON.stringify(WALLETS)};
    const account = () => [...document.querySelectorAll(t.account)].find((a) => a.querySelector(t.accountHead)?.innerText.includes(${JSON.stringify("@LABEL@")}));
    ${nav(VECTOR.walletsNav)}.click();
    if (!await until(() => account())) return 'no account';
    const item = async (text) => {
      account().querySelector(t.accountHead + ' ' + t.plus)?.click();
      const found = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => k.querySelector(t.kindName)?.innerText.trim() === text));
      if (!found || found.disabled) { document.querySelector('.pane-menu-backdrop')?.click(); await w(200); return null; }
      return found;
    };
    const kind = await item(${JSON.stringify(RESTORED.kind)});
    if (kind) {
      kind.click();
    } else {
      const key = await item('XMSS');
      if (!key) return 'no XMSS key to add';
      key.click();
      const ask = await until(() => document.querySelector(t.ask), 60000);
      if (!ask) return 'no dialog after the key';
      button(t.addVector, ask).click();
    }
    const added = () => [...document.querySelectorAll('button')].find((b) => { const l = b.getAttribute('aria-label') ?? ''; return l.startsWith('Settings of ' + ${JSON.stringify("@LABEL@")}) && l.endsWith(${JSON.stringify(RESTORED.kind)}); });
    const outcome = await until(() => document.querySelector(${JSON.stringify(RESTORED.ask)}) ? 'asked' : added() ? 'ok' : null, 60000);
    if (!outcome) return 'not added: ' + (account().querySelector('.error')?.innerText ?? buttons());
    if (outcome === 'ok') { await notNowInit(); await w(1000); }
    return outcome;
  `.replaceAll(JSON.stringify("@LABEL@"), JSON.stringify(label)));
  /** Answer the open question `answer`, and wait for the wallet of the
   * account `label`. */
  const answerXmss = (label, answer) => run(`
    const ask = document.querySelector(${JSON.stringify(RESTORED.ask)});
    if (!ask) return 'no question';
    button(${JSON.stringify("@ANSWER@")}, ask).click();
    const added = await until(() => [...document.querySelectorAll('button')].find((b) => { const l = b.getAttribute('aria-label') ?? ''; return l.startsWith('Settings of ' + ${JSON.stringify("@LABEL@")}) && l.endsWith(${JSON.stringify(RESTORED.kind)}); }), 60000);
    if (!added) return 'not added: ' + buttons();
    await notNowInit();
    await w(1000);
    return 'ok';
  `.replaceAll(JSON.stringify("@LABEL@"), JSON.stringify(label)).replace(JSON.stringify("@ANSWER@"), JSON.stringify(answer)));

  // An account of the public test phrase, typed in: its words were not
  // made here, so a copy may have signed with its XMSS key.
  const keyAddress = await addAccount(ACCOUNT, PHRASE);
  if (!/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(keyAddress ?? "")) await must("account", keyAddress);
  // Its Key pays for the XMSS wallet.
  if (rpcUrl && !(await airdrop(keyAddress, 5))) await must("airdrop", `none from ${rpcUrl}`);
  if (rpcUrl && !(await airdrop(b58encode(payer), 5))) await must("airdrop", `none from ${rpcUrl}`);
  // Its XMSS key, then its Vector wallet from the dialog that asks. The
  // chain shows no use of a key never initialized, so the app asks whether
  // another copy holds it or signed (a build before that adds it restored,
  // unasked): Yes, or not sure. Not now to setting it up, which is done
  // from its Settings.
  const asked = await addXmss(ACCOUNT);
  if (asked === "asked") {
    await sleep(800);
    await shotPage(join(out, `${name}-ask.png`));
    console.log(`${name}: asked: ${await run(`return document.querySelector(${JSON.stringify(RESTORED.ask)})?.innerText.replace(/\\s+/g, ' ') ?? '';`)}`);
    await must("answer yes", await answerXmss(ACCOUNT, RESTORED.yes));
  } else {
    await must("add the XMSS wallet", asked);
    console.log(`${name}: not asked: this build adds it restored by the rule`);
  }
  const label = await run(`return [...document.querySelectorAll('button')].map((b) => b.getAttribute('aria-label') ?? '').find((l) => l.startsWith('Settings of ' + ${JSON.stringify(ACCOUNT)}) && l.endsWith(${JSON.stringify(RESTORED.kind)}))?.slice('Settings of '.length) ?? null;`);
  if (!label) await must("label", "no Settings of the XMSS wallet");
  /** Open the Settings of the XMSS wallet, once the chain is read. */
  const openSettings = () => run(`
    ${nav(VECTOR.walletsNav)}.click();
    const gear = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === 'Settings of ' + ${JSON.stringify(label)} && visible(b)), 30000);
    if (!gear) return 'no settings: ' + buttons();
    gear.click();
    const d = await until(() => document.querySelector('.wallet-dialog'));
    if (!d) return 'no dialog';
    await until(() => !d.innerText.includes('Reading the account'), 30000);
    await w(1500);
    return 'ok';
  `);
  const closeSettings = () => run(`button(${JSON.stringify(VECTOR.cancel)}, document.querySelector('.wallet-dialog'))?.click(); await w(400); return 1;`);
  /** Shoot the open Settings with `text` scrolled into view. */
  const shotAt = async (file, text) => {
    await run(`
      const d = document.querySelector('.wallet-dialog');
      const at = [...(d?.querySelectorAll('p, button') ?? [])].find((e) => e.innerText.includes(${JSON.stringify(text)}));
      if (d && at) d.scrollTop = Math.max(0, at.offsetTop - d.offsetTop - 160);
      await w(300);
      return 1;
    `);
    await shotPage(join(out, `${file}.png`));
  };
  /** Shoot the wallet's line on the Wallets screen, scrolled into view,
   * once it says `note` or, with `gone`, once it no longer does. A line
   * shows only its warnings, so "Reading the account" is not seen there. */
  const shotRow = async (file, note, gone = false) => {
    const said = await run(`
      ${nav(VECTOR.walletsNav)}.click();
      const gear = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === 'Settings of ' + ${JSON.stringify(label)} && visible(b)), 30000);
      let line = gear;
      while (line && !line.matches('li, .wallet-line, .wallet-row')) line = line.parentElement;
      line = line ?? gear;
      const shows = await until(() => line.innerText.includes(${JSON.stringify(note)}) !== ${gone}, 30000);
      await w(1000);
      line?.scrollIntoView({ block: 'start' });
      await w(500);
      return shows ? 'ok' : 'its line ' + (${gone} ? 'still says ' : 'does not say ') + ${JSON.stringify(note)};
    `);
    await shotPage(join(out, `${file}.png`));
    await must(`the line in ${file}`, said);
  };
  const readDialog = () => run(`return document.querySelector('.wallet-dialog')?.innerText.replace(/\\s+/g, ' ') ?? 'no dialog';`);

  /** The other answer: an account of PHRASE_2 typed in, its XMSS wallet
   * answered No, only this device. Its line and Settings have no restored
   * note. */
  const freshAnswer = async () => {
    await must("fresh account", (await addAccount(RESTORED.fresh, PHRASE_2)) ? "ok" : "no account");
    const outcome = await addXmss(RESTORED.fresh);
    if (outcome !== "asked") {
      await must("add the fresh XMSS wallet", outcome);
      console.log(`${name}: not asked for ${RESTORED.fresh}: this build adds it restored by the rule`);
    } else {
      await must("answer no", await answerXmss(RESTORED.fresh, RESTORED.no));
    }
    const fresh = await run(`return [...document.querySelectorAll('button')].map((b) => b.getAttribute('aria-label') ?? '').find((l) => l.startsWith('Settings of ' + ${JSON.stringify(RESTORED.fresh)}) && l.endsWith(${JSON.stringify(RESTORED.kind)}))?.slice('Settings of '.length) ?? null;`);
    if (!fresh) await must("fresh label", "no Settings of its XMSS wallet");
    await must("fresh line", await run(`
      ${nav(VECTOR.walletsNav)}.click();
      const gear = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === 'Settings of ' + ${JSON.stringify(fresh)} && visible(b)), 30000);
      if (!gear) return 'no line';
      await w(2500);
      let line = gear;
      while (line && !line.matches('li, .wallet-line, .wallet-row')) line = line.parentElement;
      (line ?? gear).scrollIntoView({ block: 'start' });
      await w(500);
      return 'ok';
    `));
    await shotPage(join(out, `${name}-fresh-row.png`));
    await must("fresh settings", await run(`
      const gear = [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === 'Settings of ' + ${JSON.stringify(fresh)} && visible(b));
      gear.click();
      const d = await until(() => document.querySelector('.wallet-dialog'));
      if (!d) return 'no dialog';
      await until(() => !d.innerText.includes('Reading the account'), 30000);
      await w(1500);
      return 'ok';
    `));
    const text = await readDialog();
    await shotPage(join(out, `${name}-fresh-settings.png`));
    await closeSettings();
    if (outcome === "asked" && text.includes(RESTORED.note)) await must("fresh", `answered ${RESTORED.no}, it says restored`);
    console.log(`${name}: ${RESTORED.fresh}: ${text.includes(RESTORED.note) ? "restored" : "fresh"}`);
  };

  await must("settings", await openSettings());
  await shotAt(`${name}-uninitialized`, RESTORED.note);
  console.log(`${name}: before Initialize: ${(await readDialog()).match(/Restored from[^.]*\.[^.]*\.[^.]*\./)?.[0] ?? "no restored note"}`);
  if (!rpcUrl) {
    await closeSettings();
    await freshAnswer();
    console.log(`${name}: ${name}-ask, ${name}-uninitialized, ${name}-fresh-row, ${name}-fresh-settings (no DRIVE_RPC: the account is not created)`);
    return;
  }
  /** Sign the transaction on Sign with this device's keys, submit it, and
   * wait for it to land. */
  const signAndSubmit = () => run(`
    const done = async () => {
      if (!await until(() => document.body.innerText.includes(${JSON.stringify(VECTOR.landed)}) || document.body.innerText.includes('It did not land'), 60000)) return 'no outcome';
      if (!document.body.innerText.includes(${JSON.stringify(VECTOR.landed)})) return document.querySelector('.submit-progress')?.innerText ?? 'did not land';
      await w(1000);
      [...document.querySelectorAll('.submit-progress button')].find((b) => visible(b) && /Close|Done|Hide/.test(b.innerText))?.click();
      await w(500);
      return 'ok';
    };
    for (let i = 0; i < 40; i++) {
      if (document.querySelector('.submit-progress')) return await done();
      const error = document.querySelector('main .error, [role=alert].error');
      if (error && visible(error) && /restored|nothing was signed/i.test(error.innerText)) return 'refused: ' + error.innerText;
      const enabled = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.disabled && !b.closest('nav'));
      const submit = enabled.find((b) => b.innerText.trim() === ${JSON.stringify(VECTOR.submit)});
      const sign = enabled.find((b) => /^Sign( transaction| authorization)?( and submit)?( \\(\\d+\\))?$/.test(b.innerText.trim()));
      (submit ?? sign)?.click();
      await w(1500);
    }
    return 'not sent: ' + buttons();
  `);
  await must("initialize", await run(`button(${JSON.stringify(VECTOR.initialize)}, document.querySelector('.wallet-dialog'))?.click(); await w(1500); return 'ok';`));
  await must("initialize", await signAndSubmit());
  await sleep(2000);

  // Initialized, restored: its row and its Settings before it rotates.
  await shotRow(`${name}-row`, RESTORED.note);
  await must("settings", await openSettings());
  await shotAt(`${name}-settings`, RESTORED.note);
  console.log(`${name}: restored: ${(await readDialog()).match(/Restored from[^.]*\.[^.]*\.[^.]*\./)?.[0] ?? "no restored note"}`);

  // Rotate key in its Settings, with nothing scanned: the rotation opens on
  // Review and Sign, or the build says why it cannot.
  const pressed = await run(`
    const d = document.querySelector('.wallet-dialog');
    const rotate = await until(() => button(${JSON.stringify(RESTORED.rotate)}, d));
    if (!rotate) return 'no ' + ${JSON.stringify(RESTORED.rotate)} + ': ' + buttons();
    rotate.click();
    const outcome = await until(() => {
      const error = document.querySelector('.wallet-dialog .error');
      if (error && visible(error)) return 'error: ' + error.innerText;
      const cards = [...document.querySelectorAll('.ix-card')];
      if (cards.some((c) => c.innerText.includes(${JSON.stringify(RESTORED.rotateRow)}))) return 'review';
      // Opened, its programs looked up, and not explained: no IDL to name
      // the row by, which waiting does not change.
      if (cards.length && !document.body.innerText.includes('Looking for the IDLs') && cards.some((c) => c.innerText.includes(${JSON.stringify(NO_IDL)}))) return 'no idl';
      return null;
    }, 60000);
    return outcome ?? 'nothing happened: ' + buttons();
  `);
  if (pressed === "no idl") {
    await shotPage(join(out, `${name}-rotate.png`));
    await must("Rotate key", NO_IDL_HELP);
  }
  if (pressed !== "review") {
    // The build before this fix: the dead end, shot where it is said.
    await shotAt(`${name}-rotate`, pressed.replace(/^error: /, "").slice(0, 40));
    await must("Rotate key", pressed);
  }
  await run(`
    await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
    await w(1500);
    [...document.querySelectorAll('.ix-card')].find((c) => c.innerText.includes(${JSON.stringify(RESTORED.rotateRow)}))?.scrollIntoView({ block: 'start' });
    await w(500);
    return 1;
  `);
  await shotPage(join(out, `${name}-rotate.png`));
  await must("send the rotation", await signAndSubmit());
  await sleep(2000);

  // The move landed: the account holds the commitment to its next key, its
  // row says so, and its Settings offer the transaction that gives it that key.
  // Its line keeps the note behind its (i), labelled with what it says:
  // opened for the shot.
  await must(`the line in ${name}-row-rotating`, await run(`
    ${nav(VECTOR.walletsNav)}.click();
    const tip = await until(() => document.querySelector('[aria-label=' + JSON.stringify(${JSON.stringify(RESTORED.rotatingRow)}) + ']'), 30000);
    if (!tip) return 'no line says ' + ${JSON.stringify(RESTORED.rotatingRow)};
    tip.scrollIntoView({ block: 'center' });
    tip.focus();
    tip.click();
    await w(800);
    return 'ok';
  `));
  await shotPage(join(out, `${name}-row-rotating.png`));
  await must("settings", await openSettings());
  await shotAt(`${name}-rotating`, RESTORED.finish);
  await must("finish the rotation", await run(`
    const finish = await until(() => button(${JSON.stringify(RESTORED.finish)}, document.querySelector('.wallet-dialog')), 30000);
    if (!finish) return 'no ' + ${JSON.stringify(RESTORED.finish)} + ': ' + buttons();
    finish.click();
    await until(() => document.querySelector('.ix-card'), 30000);
    await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
    await w(1500);
    return 'ok';
  `));
  await shotPage(join(out, `${name}-finish.png`));
  await must("send the next key's Initialize", await signAndSubmit());
  await sleep(2000);

  // Landed: the row installs the next key as the Wallets screen reads it.
  await shotRow(`${name}-row-landed`, RESTORED.note, true);
  await must("settings", await openSettings());
  const after = await readDialog();
  await shotAt(`${name}-landed`, RESTORED.rotate);
  if (after.includes(RESTORED.note)) await must("landed", `still restored: ${after.slice(0, 400)}`);
  console.log(`${name}: after it landed: ${after.match(/Nonce[^A-Z]*|Recovery phrase [^.]*/g)?.join(" | ") ?? after.slice(0, 200)}`);
  await closeSettings();

  // And it signs: SOL sent to its address, moved out to Main by its key.
  const address = await run(`
    ${nav(VECTOR.walletsNav)}.click();
    await w(1000);
    let card = await until(() => [...document.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === 'Settings of ' + ${JSON.stringify(label)} && visible(b)));
    while (card && !card.querySelector('code')) card = card.parentElement;
    const shown = card?.querySelector('code')?.innerText.trim();
    return /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(shown ?? '') ? shown : null;
  `);
  if (!address || !(await airdrop(address, 0.05))) await must("airdrop", `no SOL reached ${address ?? "its address"}`);
  await must("settings", await openSettings());
  await must("move out", await run(`
    const out = await until(() => button('Move everything out', document.querySelector('.wallet-dialog')), 20000);
    if (!out) return 'no Move everything out: ' + buttons();
    out.click();
    const migrate = await until(() => document.querySelector('.modal.migrate'));
    if (!migrate) return 'no Migrate';
    await w(800);
    const to = [...migrate.querySelectorAll('label, .picker')].find((l) => l.innerText.trim().startsWith('To'))?.querySelector('input');
    if (!to) return 'no To field';
    to.focus();
    type(to, ${JSON.stringify(b58encode(payer))});
    const main = await until(() => [...migrate.querySelectorAll('.picker-menu button')].find((b) => b.innerText.includes(${JSON.stringify(b58encode(payer).slice(0, 5))})));
    if (!main) return 'Main not offered as To';
    main.click();
    const go = await until(() => { const b = [...migrate.querySelectorAll('.btn-row button')].find((b) => b.innerText.trim() === 'Migrate'); return b && !b.disabled && b; }, 30000);
    if (!go) return 'Migrate not enabled: ' + migrate.innerText.slice(0, 400);
    go.click();
    await w(2000);
    return 'ok';
  `));
  await must("the wallet signs", await signAndSubmit());
  console.log(`${name}: ${label} signed a send that landed, with its next key`);
  await freshAnswer();
  console.log(`${name}: ${name}-ask, ${name}-uninitialized, ${name}-row, ${name}-settings, ${name}-rotate, ${name}-row-rotating, ${name}-rotating, ${name}-finish, ${name}-row-landed, ${name}-landed, ${name}-fresh-row, ${name}-fresh-settings`);
};

// ---- dialogs: what the keyboard does in each ----

// The way into each dialog: a section of the sidebar, then what is pressed in
// turn, each a selector, a button's text, or `menu of X`, the three dots
// beside X's Settings. `over` opens it over the dialog of the row before it.
// `field` is one that opens with the keyboard in its field. The pull requests
// that change the screens change this table.
const HEAD = ".seed-head"; // an account's header
const DIALOGS = [
  { name: "add-wallet", tab: "Wallets", press: ["Add wallet"] },
  { name: "wallet-settings", press: ["[aria-label='Settings of Programmatic 0']"] },
  { name: "wallet-details", press: ["[aria-label='Details of Programmatic 0']"] },
  { name: "key-settings", press: ["[aria-label='Settings of Hot 0']"] },
  { name: "wallet-rename", press: ["menu of Offline 0", "Rename"], field: true },
  { name: "wallet-remove", press: ["menu of Offline 0", "Remove"] },
  { name: "account-rename", tab: "Wallets", press: [`${HEAD} [aria-label='More actions']`, "Rename"], field: true },
  { name: "account-add-sub", press: [`${HEAD} [aria-label='More actions']`, "Add sub-account"], field: true },
  { name: "account-remove", press: [`${HEAD} [aria-label='More actions']`, "Remove"] },
  { name: "export-keys", press: ["[aria-label='More wallet actions']", "Export public keys"] },
  { name: "migrate", tab: "Wallets", press: ["[aria-label='More wallet actions']", "Migrate wallet"] },
  { name: "manage-tokens", press: ["[aria-label='More wallet actions']", "Manage tokens"] },
  { name: "send", tab: "Portfolio", press: ["Send"] },
  { name: "watched", press: ["[aria-label='More portfolio actions']", "Watched addresses"] },
  { name: "new-stake", tab: "Stake", press: ["New stake"] },
  { name: "templates", tab: "Build", press: ["Templates"], keep: true },
  { name: "templates-discard", press: ["Edit a copy", "TYPE", "Cancel"], over: true },
  { name: "connections", tab: "Settings", press: ["Manage connections"] },
  { name: "book-export", tab: "Address Book", press: ["[aria-label='More address book actions']", "Export"] },
  { name: "book-import", press: ["[aria-label='More address book actions']", "Import"] },
  { name: "book-add", press: ["Add address"], keep: true },
  { name: "unlock-prompt", press: ["LOCK"], over: true, field: true },
];

/** Opens each dialog as a person does, shoots it at both widths, and on a
 *  build with `Modal` fails unless it is named, has the keyboard and keeps
 *  it, and Escape closes it alone and gives the keyboard back. */
const dialogsScreen = async () => {
  if (!windows) {
    console.error("dialogs presses keys through WebView2's debugger: Windows only");
    stop(2);
  }
  const mouse = (type, at) => send("Input.dispatchMouseEvent", { type, ...at, button: type === "mouseMoved" ? "none" : "left", clickCount: 1 });
  const keys = { Escape: 27, Tab: 9 };
  const key = async (name, shift = false) => {
    const press = { key: name, code: name, windowsVirtualKeyCode: keys[name], modifiers: shift ? 8 : 0 };
    await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...press });
    await send("Input.dispatchKeyEvent", { type: "keyUp", ...press });
    await sleep(80);
  };
  const pre = `
    const all = () => [...document.querySelectorAll('.modal')];
    const top = () => all().at(-1);
    const stops = () => [...top().querySelectorAll('a[href], button, input, select, textarea, summary, [tabindex]')].filter((e) => e.tabIndex >= 0 && !e.disabled && e.getClientRects().length);
    const has = () => { const e = document.activeElement; return e === top() ? 'the dialog' : top()?.contains(e) ? e.tagName.toLowerCase() : 'the page: ' + e.tagName; };
  `;
  const look = (body) => run(`${pre} ${body}`);
  const press = async (what) => {
    if (what === "LOCK") {
      // Under the dialog, where a press cannot reach it: locks, then asks.
      await look(`for (let i = 0; i < 2; i++) { document.querySelector('.lock-toggle').click(); await w(400); } return 1;`);
      return true;
    }
    if (what === "TYPE") {
      await look(`const text = await until(() => top().querySelector('textarea')); type(text, text.value + '\\n'); await w(200); return 1;`);
      return true;
    }
    const at = await look(`
      const what = ${JSON.stringify(what)};
      const root = document.querySelector('.pane-menu-list') ?? top() ?? document.querySelector('.content');
      const find = () => {
        if (/^[.[]/.test(what)) return [...root.querySelectorAll(what)].find(visible);
        if (!what.startsWith('menu of ')) return [...root.querySelectorAll('button')].find((b) => visible(b) && b.innerText.trim() === what);
        let line = document.querySelector('[aria-label="Settings of ' + what.slice(8) + '"]');
        while (line && !line.querySelector('[aria-label="More actions"]')) line = line.parentElement;
        return line?.querySelector('[aria-label="More actions"]');
      };
      const el = await until(find, 5000);
      if (!el) return null;
      // Where the keyboard should come back to: a menu's item goes with it.
      window.__from = el.closest('.pane-menu')?.querySelector('button') ?? el;
      el.scrollIntoView({ block: 'center' });
      await w(100);
      const r = el.getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    `);
    if (!at) return false;
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await mouse(type, at);
    await sleep(250);
    return true;
  };
  // A blinking caret would differ from one shot to the next.
  await evaluate(`(() => { const s = document.createElement('style'); s.textContent = '* { caret-color: transparent !important; }'; document.head.appendChild(s); return 1; })()`);
  await evaluate(`(() => { document.querySelectorAll('.toast .toast-close, .toast button[aria-label="Dismiss"]').forEach((b) => b.click()); return 1; })()`);
  let failed = 0;
  // DRIVE_DIALOGS=2/3 takes the second third of the sections, to run the
  // parts side by side.
  const [part, parts] = (process.env.DRIVE_DIALOGS ?? "1/1").split("/").map(Number);
  let section = -1;
  for (const { name, tab, press: way, over, keep, field } of DIALOGS) {
    if (tab) section++;
    if (section % parts !== part - 1) continue;
    if (tab) await run(`[...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === ${JSON.stringify(tab)}).click(); await w(500); return 1;`);
    const before = await look(`return all().length;`);
    let missing = null;
    for (const what of way) if (!missing && !(await press(what))) missing = what;
    if (missing || !(await look(`return !!await until(() => all().length > ${before}, 5000);`))) {
      console.log(`dialogs ${name}: not opened${missing ? `, no ${missing}` : ""}`);
      failed++;
      continue;
    }
    await mouse("mouseMoved", { x: 2, y: 2 });
    await sleep(350);
    await shotPage(join(out, `dialog-${name}.png`));
    await resize({ width: PHONE_WIDTH, height: VIEW.height });
    await sleep(250);
    await shotPage(join(out, `dialog-${name}-phone.png`));
    await resize(VIEW);
    await sleep(150);
    if (!(await look(`return !!top().closest('[data-modal]');`))) {
      // A build from before `Modal`: nothing to check, only to close.
      if (keep) continue;
      await look(`const b = [...top().querySelectorAll('button')].find((b) => /^(Cancel|Close|Done)$/.test(b.innerText.trim())); b.click(); await w(400); return 1;`);
      if (over) await look(`while (top()) { const n = all().length; (button('Discard') ?? [...top().querySelectorAll('button')].find((b) => /^(Cancel|Close|Done)$/.test(b.innerText.trim()))).click(); await until(() => all().length < n, 1000); } return 1;`);
      continue;
    }
    const wrong = [];
    const expect = (what, got, want) => got === want || wrong.push(`${what}: ${got}, not ${want}`);
    expect("named", await look(`const m = top(); return !!m.getAttribute('aria-label') && m.getAttribute('aria-modal') === 'true' && /dialog$/.test(m.getAttribute('role'));`), true);
    expect("opens with", await look(`return has();`), field ? "input" : "the dialog");
    // Round the end both ways, and from the middle.
    await look(`stops().at(-1).focus(); return 1;`);
    await key("Tab");
    expect("Tab from the last", await look(`return document.activeElement === stops()[0];`), true);
    await key("Tab", true);
    expect("Shift+Tab from the first", await look(`return document.activeElement === stops().at(-1);`), true);
    for (let i = 0; i < 4; i++) {
      await key("Tab");
      expect("Tab", await look(`return top().contains(document.activeElement) || has();`), true);
    }
    // With the keyboard nowhere, as when its button was disabled.
    if (over) await look(`document.activeElement.blur(); return 1;`);
    if (keep) {
      await look(`window.__under = document.activeElement; return 1;`);
      continue;
    }
    await key("Escape");
    expect("dialogs after Escape", await look(`await until(() => all().length < ${before + 1}, 3000); await w(100); return all().length;`), before);
    if (over) {
      expect("back to", await look(`return top().contains(document.activeElement);`), true);
      // The one under it, however it asks before it goes.
      await key("Escape");
      await sleep(300);
      if (await look(`return !!button('Discard');`)) await press("Discard");
      expect("dialogs after a second Escape", await look(`await until(() => !top(), 3000); return all().length;`), 0);
    } else {
      expect("the keyboard is back", await look(`return document.activeElement === window.__from;`), true);
    }
    console.log(`dialogs ${name}: ${wrong.length ? wrong.join("; ") : "ok"}`);
    failed += wrong.length ? 1 : 0;
    await look(`while (top()) { const n = all().length; const b = [...top().querySelectorAll('button')].find((b) => /^(Cancel|Close|Done|Discard)$/.test(b.innerText.trim())); if (!b) break; b.click(); await until(() => all().length < n, 2000); } return 1;`);
  }
  if (failed) stop(1);
};

// ---- typed-signer: an account's ML-DSA-44 key as a wallet of its own (SIMD-0759) ----

// What the scenario reads, beside WALLETS, VECTOR and REFILL. The pull
// requests that change them change this table.
const TYPED = {
  key: "ML-DSA-44", // the key and its wallet, one entry of the +, and the wallet's chip on its row
  vector: "Vector · ML-DSA-44", // the same key's Vector wallet, in the +
  ask: ".modal.typed-ask", // what is said before it is added
  add: "Add wallet", // its button
  proposal: "still a proposal", // what the dialog must say
  offeredNext: "Its Vector wallet, which works on every network, is offered next.", // and how it ends
  added: "ML-DSA-44 wallet added", // the title of the dialog that follows, which offers its Vector wallet
  sha: "SHA-256", // what nothing on the list names the key by
  copyKey: "Copy public key", // in its row's menu, as on a key's line
  removesKey: "This removes the ML-DSA-44 key and its wallet from this device.", // what Remove says first
  removeFirst: "Remove that wallet first.", // why Remove is disabled beside the key's Vector wallet
  note: "Cannot act on this network", // its row's note, by name
  noteText: "This network does not take ML-DSA-44 signatures yet (SIMD-0759). Nothing sent to this address can be moved until it does.",
  cannotSend: "cannot send on this network", // why its Send is disabled
  facts: ".typed-signer-facts", // its Settings' facts
  v2: "v2 format (SIMD-0759)", // Review and Sign's line about the format
  hash: "Message hash", // what names a v2 transaction, on Review and on Submit
  hashValue: ".tx-id-value", // it on Review, 64 hex digits, before anyone signs (signing takes a fresh blockhash, and with it another hash)
  sentHash: ".submit-id-label", // its label on Submit, once the node took it
  landed: "It landed.", // Submit, on a node that takes v2 transactions
  notLanded: "It did not land.", // Submit, on one that does not
  refused: "This node does not take v2 transactions (SIMD-0759)", // and why
  back: "Back to review", // its button
  signed: "signed · 2,420 bytes", // the row of a signature of its key that is in
  inspect: "Inspect", // Review and Sign's other view
  size: "/ 8,192 bytes", // its size, against what a v2 transaction holds
  sizeValue: "([\\d,]+) / 8,192 bytes", // and how it is read there
  paysFees: "Pays fees", // the picker of a wallet's Settings
  summary: "Summary", // Review and Sign's first view
  sentId: ".submit-sig", // Submit's id of what it sent
  clear: "Clear", // Submit's button that leaves it
  view: "View transaction", // and the one that opens it in History
  signerRow: ".signer-row", // a row of Review and Sign's Signatures
  notInitialized: "Not initialized", // what a Vector wallet's Settings say before its account exists
  tooLarge: "This node does not take a transaction as large as this one", // Submit, on a node whose largest transaction is smaller
  signNav: "Review and Sign", // the navigation's item
  paste: "Paste here…", // its paste box's placeholder
  handed: "It can be handed to another device", // Review and Sign's line about the format, on a v2 transaction
  share: "Share with another device", // its button, and the dialog's title
  shareTabs: ["Transaction", "Signatures"], // the dialog's tabs that are shot
  individual: "Individual", // the Signatures tab's one code per signature
  typedEntry: "ML-DSA-44 signature", // what the code of the key's signature says it carries, in its caption
  deadRpc: "http://127.0.0.1:9", // a custom network that does not answer: with no DRIVE_RPC nothing leaves this machine
};

/** typed-signer with no DRIVE_RPC: an unsigned v2 transaction that the
 * account's ML-DSA-44 key pays and Main signs too, a transfer each, on a
 * blockhash of 32 ones, as base64. Made by wallet-core from the public test
 * phrase's ML-DSA-44 key at sub-account 0 (4hJRbYbq…Aep2E) and Main's key
 * (32 bytes of 1): 3,981 bytes, its ML-DSA-44 entry laid out. */
const TYPED_V2_WIRE = "ggIAAQwAAAABAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQIDNuX+nZJ/P/Q3rZaK6VVhTagrvWj9QlH82ML9sekPhZuKiOPddAnxlf1S2y08ul1yymcJvx2UEhvzdIgBtA9vXAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAgBoGAAAAAAQCAgwAAgIMAAABAgAAAICWmAAAAAAAAQACAAAAAQAAAAAAAAAB/zr3T86mmvti1OSFKrlXr5vFc/BucRr8CjUmfHIC+rNHnDtiUPLdPTRid4S26ujrKdQ+9nZhUxnZttMkWjhhx+v0d4UAfffNby0oBUWRpLdcKK4d6d0rsH28hdvDRZ30X1p71X7h+xR2xLYB70LreTbfa5Ks+IJB1Ttp169jbENCOLpkq6FGZeuZqQLpf0vuzpCfcfKr4ApR4oa3aDn/Hk71gYXUZ5P/1o9TvrmByI8AyxICnKEUqXg9mqcfPMSJcKnVuTe7xKnq2iqnNA61lfhVVpwkLLT4x35YKs1FQeb3XUZUjvGUEsz2kfkNaPHtjNchxrO6ho0ReFubVmBGH23bbQy2zCvym9c7ukrbuuh4NBNHDf0ltHE4HA5Uf47+jlTjO/Hg4sDxNyN/SxuT78YFmIBSgpY4wL0J15CmZq/CiNYGTEsk4V0w/SPnh09yWhz69wzc9Lqty89tCQxroy7jetzszvGDQVayctLHSIZbFvd1jB8cc5UCNiPucy2Tvm3Vr1aFEPQim3Skxzv2uA8+ET8AoJjW7W0Gaoln6OVX2Qr5ixa5dr8EplQvYQ3yKrGThR0hR6LV9BRLroSivugNitTeyPKdSIG2vTnGCo5k9XTR1/jS/X7f05igEJIbKVNQR4jAkQP3hb6StJqEFNdWHJ9BEenhoOlVakEWuseixqXh8jbelaFmM61fOouId5r/HdR1Xthjb7332FWoJROzTHBopUTvO6ZAv8lk3cka6qK5PfOqnClhce/QeYYdprf99x2g/DGD1ieLmxz1vVKAQqPjTzob+2J+Hmoqz7bwIi0qQaIEkOfD7PfWnn15nBeOrHLiQ/jSwlMUplWEO0rkWSkh36tJ3Fn58fLxjgBdA+mrG0s0IBSY5Z8rJTSr+Cf4Opgb6RMB4mPI1L7BKHLJPCM37+z69FOT5uKGWCs0qLDfCpOLiMNO18BdMzXl9Swqfegj2/d0YozE85BYXXdNxwbMXZpD7zbYnB0E1bELZyt30mx9O00swugZlcqxA6nLMhq+kn1RFDm6KdsVWLpzU9U93xvfJ0Jevl3tnkKpSxUXhMkIygZX88BAxD4AjZpAU4Zd8QhYYo3/WTm14H3HEO+NOW80mTDwp4APryNZwp7ub9/nUNRUGEsfSnGFGRYEL6OkbIfPK6CX0FpNbPwS1uT8LHpEidaVQw9ZetOKs65Us1OTYOKy05UpTA8aNoLejgTGOyRyK4/ZKKvBTQSQaaoRcjXxXk32RNWq8jAbew1fE5e4BEKArg6YDFqjMK0ZTXmFNAxU3j1qF3e8PaJ+JKwEtbFkkW0RbAkcmVHJFWIRPZiHH+T9KL3XiqSJApBn5UljQv+gjeYNkMdMkc+HLCePPMAaDir4pMoq1n8XDZ3yAHlGrwdbb5QdTUAjP8UT2WJyw60ObO+u5tNeUaIx6tkEji0dSzxoKI1Rhe6s0xgaacCTt0ykCHAK7gKYA40fLpfdxsgS7pq9ShGJi/aYozcjJ7Vy8/W0xNgIQrPtFRyfaDhsxckUwQn0pEFNYkM2qb/C+mkL1pRyy+Af/dnuHlX8N/7PfwIdSaew9lzw1AcbO3gnGa1qsCERVRlGVpZFcX3d19g+UPRHLuaMpMjS5UEy2X/Wq5w5G871uQ4EABWwVL1QO6Rh/3WJizNYJ/IvGZhCVU39PsoihRzS1E21TNCc52hmjqTEjlf9KEJq5lJ0CBNZsd4NGUpb+vI+P5GMlM+YSBmzkVkAue5vK6YAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/** Where DRIVE_RPC's node has the transaction Submit said landed (`said`,
 * a step's answer that ends with its id): printed. A v2 transaction is
 * asked for by the name the node takes for one, its message hash and
 * thirty-two 0xff bytes in base58. A node that names it otherwise finds
 * nothing, which is printed too: Submit's word that it landed is what the
 * scenario goes by. */
const landedOnNode = async (tag, said) => {
  const named = String(said).split(": ").pop();
  const id = /^[0-9a-f]{64}$/.test(named) ? b58encode(Buffer.concat([Buffer.from(named, "hex"), Buffer.alloc(32, 0xff)])) : named;
  const ask = async (method, params) => (await (await fetch(rpcUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  })).json()).result;
  try {
    const status = (await ask("getSignatureStatuses", [[id], { searchTransactionHistory: true }]))?.value?.[0];
    const read = await ask("getTransaction", [id, { encoding: "base64", commitment: "confirmed", maxSupportedTransactionVersion: 2 }]);
    const wire = read?.transaction?.[0];
    console.log(`${tag}: on the node: ${id}: ${status ? `slot ${status.slot}, ${status.confirmationStatus}, err ${JSON.stringify(status.err)}` : "not found by that name"}${wire ? `, ${Buffer.from(wire, "base64").length} bytes, fee ${read.meta?.fee}, ${read.meta?.computeUnitsConsumed} CU` : ""}`);
  } catch (e) {
    console.log(`${tag}: on the node: ${id}: ${e.message}`);
  }
};

/** typed-signer, on a node that takes v2 transactions: the key's Vector
 * wallet is paid for by the key's own wallet, so that no Ed25519 key signs
 * anything. Its account is created, unless the node has it already, and it
 * sends: each one v2 transaction, the fee payer's ML-DSA-44 signature after
 * its message and, in a send, the Verify's in it.
 *
 * A node may take v2 transactions and none as large as these (5,283 bytes
 * to create, about 6,542 to send). What it refuses for its size is said,
 * and then paid by Main, an Ed25519 key, in a v1 transaction that has to
 * land, so that the programs on the node are still driven. It answers the
 * shots taken, and what the key's own wallet could not pay for: the
 * scenario fails on any. */
const typedPaysForVector = async ({ name, step, signAndSubmit, tall }) => {
  const shots = [];
  const failures = [];
  const shot = async (file, whole = false) => {
    if (whole) await tall();
    await shotPage(join(out, `${name}-${file}.png`));
    if (whole) await resize(VIEW);
    shots.push(file);
  };
  const main = b58encode(payer);
  const lib = `
    // Submit, or the refusal Review keeps, left behind.
    const leave = async () => {
      const submit = document.querySelector('.submit-progress');
      [...(submit?.querySelectorAll('button') ?? [])].find((b) => visible(b) && [t.clear, t.back].includes(b.innerText.trim()))?.click();
      await until(() => !document.querySelector('.submit-progress'));
      await w(500);
      nav(t.walletsNav).click();
      await until(() => rowOf(t.vector));
    };
    // The Vector wallet's Settings, read from the chain.
    const settings = async () => {
      nav(t.walletsNav).click();
      const gear = await until(() => own(rowOf(t.vector)).find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Settings of') && visible(b)));
      if (!gear) return null;
      gear.click();
      const dialog = await until(() => document.querySelector('.wallet-dialog'));
      if (!dialog) return null;
      await w(1500);
      await until(() => !dialog.innerText.includes('Reading'), 30000);
      await w(1000);
      return dialog;
    };
    const paysFees = (dialog) => [...dialog.querySelectorAll('.picker')].find((p) => p.querySelector('label')?.innerText.trim().startsWith(t.paysFees));
    // An address as a picker writes it: its two ends.
    const names = (text, address) => text.includes(address.slice(0, 4)) && text.includes(address.slice(-4));
    // Review and Sign, built: its signers. With typed, it is a v2
    // transaction and every signature it needs is an ML-DSA-44 one. An
    // Authority row is no signer of the transaction: it is the Vector
    // wallet's key, whose signature goes in the Verify.
    const review = async (typed) => {
      if (!await until(() => document.body.innerText.includes(t.reviewed) && document.querySelector(t.signerRow), 90000)) return 'not on Review: ' + (document.querySelector('.modal .error, .wallet-dialog .error, .error')?.innerText ?? buttons());
      await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
      await w(2500);
      const rows = [...document.querySelectorAll(t.signerRow)].map((r) => r.querySelector('.signer-role')?.innerText.trim() + ' ' + [...r.querySelectorAll('.chip')].map((c) => c.innerText.trim()).join(', '));
      if (!typed) return document.body.innerText.includes(t.v2) ? 'Review says ' + t.v2 + ' of a transaction an Ed25519 key pays for' : 'ok: ' + rows.join(' | ');
      if (!document.body.innerText.includes(t.v2)) return 'Review does not say ' + t.v2;
      const id = document.querySelector(t.hashValue)?.innerText.trim() ?? '';
      if (!/^[0-9a-f]{64}$/.test(id)) return 'Review does not name it by its ' + t.hash + ': ' + id;
      const other = rows.filter((r) => !/^authority /i.test(r) && !r.includes(t.key));
      if (other.length) return 'a signer that is no ' + t.key + ' key: ' + other.join(' | ');
      if (rows.some((r) => r.includes(t.ed25519))) return 'an Ed25519 signer: ' + rows.join(' | ');
      return 'ok: ' + rows.join(' | ');
    };
  `;
  /** Pays fees, in the Vector wallet's Settings: the ML-DSA-44 wallet,
   * which a custom network offers, or Main. Left open. */
  const paidBy = (typed) => step(`vector paid by ${typed ? TYPED.key : "Main"}`, `
    ${lib}
    await leave();
    const payer = ${typed ? "rowOf(t.key).querySelector('.addr-full code')?.innerText.trim()" : JSON.stringify(main)};
    const dialog = await settings();
    if (!dialog) return 'no Settings of its Vector wallet';
    const picker = paysFees(dialog);
    if (!picker) return 'no ' + t.paysFees + ' in its Settings';
    const chosen = () => paysFees(document.querySelector('.wallet-dialog'))?.querySelector('.picker-button')?.innerText.replace(/\\s+/g, ' ').trim() ?? '';
    if (!names(chosen(), payer)) {
      picker.querySelector('.picker-button').click();
      const items = await until(() => { const i = [...picker.querySelectorAll('.picker-menu .picker-item')]; return i.length && i; }, 5000);
      if (!items) return 'its ' + t.paysFees + ' did not open';
      const found = items.filter((i) => names(i.innerText, payer));
      if (found.length !== 1) return payer + ' is not one of: ' + items.map((i) => i.innerText.replace(/\\s+/g, ' ').trim()).join(' / ');
      found[0].click();
      await w(500);
      button(t.saveSettings, dialog).click();
      if (!await until(() => !document.querySelector('.wallet-dialog'))) return 'its Settings stayed open: ' + (document.querySelector('.wallet-dialog .error')?.innerText ?? '');
      await w(800);
      if (!await settings()) return 'no Settings of its Vector wallet';
    }
    if (!names(chosen(), payer)) return t.paysFees + ' says: ' + chosen();
    const not = document.querySelector('.wallet-dialog .payer-not-taken');
    return not ? 'its Settings say: ' + not.innerText : 'ok: ' + chosen();
  `);
  const shut = () => run(`button(${JSON.stringify(VECTOR.cancel)}, document.querySelector('.wallet-dialog'))?.click(); await until(() => !document.querySelector('.wallet-dialog'), 3000); await w(400); return 1;`);
  /** Initialize, in its Settings, open: "ok: to create" on Review and
   * Sign, or "ok: already created" where the node has its account. */
  const initialize = (typed) => step(`vector account${typed ? "" : ", paid by Main"}`, `
    ${lib}
    const dialog = document.querySelector('.wallet-dialog');
    if (!dialog) return 'no Settings of its Vector wallet';
    const initialize = button(t.initialize, dialog);
    if (!initialize) return dialog.innerText.includes(t.notInitialized) ? 'not initialized, and no ' + t.initialize + ': ' + buttons() : 'ok: already created';
    if (initialize.disabled) return t.initialize + ' is disabled: ' + initialize.title;
    initialize.click();
    const read = await review(${JSON.stringify(typed)});
    return read.startsWith('ok') ? 'ok: to create: ' + read.slice(4) : read;
  `);
  /** Inspect's size of what is on Review and Sign, and back to Summary. */
  const inspect = async (what, file) => {
    await step(what, `
      button(t.inspect)?.click();
      await w(1500);
      const size = document.body.innerText.match(new RegExp(t.sizeValue));
      return size ? 'ok: ' + size[0] : 'Inspect does not say ' + t.size;
    `);
    await shot(file, true);
    await run(`button(${JSON.stringify(TYPED.summary)})?.click(); await w(800); return 1;`);
  };
  /** What the key's own wallet was to pay for and the node did not take:
   * kept, to fail on. Anything but its size stops here. */
  const refusedForSize = async (what, said) => {
    if (!String(said).startsWith("ok: too large")) {
      console.error(`${name}: ${what}: it did not land on ${rpcUrl}`);
      stop(1);
    }
    failures.push(`${what}, paid by its ${TYPED.key} wallet, did not land: ${String(said).slice(4)}`);
    if (!(await airdrop(main, 1))) {
      console.error(`${name}: no airdrop to Main from ${rpcUrl}`);
      stop(1);
    }
  };
  /** The same, paid by Main: it has to land. */
  const mustLand = async (what) => {
    const said = await signAndSubmit(what, false);
    if (!String(said).startsWith("ok: landed")) {
      console.error(`${name}: ${what}: it did not land on ${rpcUrl}`);
      stop(1);
    }
    await landedOnNode(name, said);
  };

  await paidBy(true);
  await shot("vector-settings");
  // Its account: created by a v2 transaction the ML-DSA-44 wallet pays for
  // and signs alone, unless the node has it from an earlier run.
  const account = await initialize(true);
  if (String(account).startsWith("ok: to create")) {
    await shot("vector-review-create", true);
    await inspect("vector create inspect", "vector-inspect-create");
    const said = await signAndSubmit("vector create");
    await shot("vector-submit-create");
    if (String(said).startsWith("ok: landed")) {
      await landedOnNode(name, said);
    } else {
      await refusedForSize("the creation of its Vector account", said);
      await paidBy(false);
      await initialize(false);
      await mustLand("vector create, paid by Main");
      await paidBy(true);
    }
  }
  await shut();
  // Created: its Settings offer no Initialize, once the node shows it.
  await step("vector created", `
    ${lib}
    await leave();
    for (let i = 0; i < 10; i++) {
      const dialog = await settings();
      if (!dialog) return 'no Settings of its Vector wallet';
      if (!button(t.initialize, dialog) && !dialog.innerText.includes(t.notInitialized)) return 'ok';
      button(t.cancel, dialog)?.click();
      await w(3000);
    }
    return t.initialize + ' is still offered';
  `);
  await shot("vector-created");
  await shut();
  // SOL at its address, and a send of some of it to Main.
  const vector = (await run(`${step.pre} return rowOf(t.vector).querySelector('.addr-full code')?.innerText.trim();`)) ?? "";
  if (!(await airdrop(vector, 1))) {
    console.error(`${name}: no airdrop to ${vector} from ${rpcUrl}`);
    stop(1);
  }
  const send = (typed) => step(`vector send${typed ? "" : ", paid by Main"}`, `
    ${lib}
    nav(t.settingsNav).click();
    await w(500);
    nav(t.walletsNav).click();
    const ready = await until(() => { const r = rowOf(t.vector); return r?.querySelector('.balance') && r; }, 40000);
    if (!ready) return 'no balance on its row';
    const send = own(ready).find((b) => b.classList.contains('wallet-send'));
    if (!send || send.disabled) return 'Send is disabled: ' + (send?.title ?? '');
    send.click();
    const to = await until(() => modal() && field(t.to, modal())?.querySelector('input'), 20000);
    if (!to) return 'no ' + t.to + ' field';
    type(to, ${JSON.stringify(main)});
    await w(500);
    to.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    to.blur();
    await w(500);
    type(field(t.amount, modal())?.querySelector('input'), '0.01');
    await w(500);
    button(t.review, modal())?.click();
    return await review(${JSON.stringify(typed)});
  `);
  await send(true);
  await shot("vector-review", true);
  await inspect("vector inspect", "vector-inspect");
  // The key signs twice: the Verify's message, then the transaction.
  const said = await signAndSubmit("vector sign and submit");
  await shot("vector-submit");
  if (String(said).startsWith("ok: landed")) {
    await landedOnNode(name, said);
    // History names it by the same hash.
    const hash = String(said).split(": ").pop();
    await step("vector history", `
      button(t.view, document.querySelector('.submit-progress'))?.click();
      if (!await until(() => !document.querySelector('.submit-progress'))) return 'Submit stayed open';
      if (!await until(() => document.body.innerText.replace(/\\s+/g, '').includes(${JSON.stringify(hash)}), 30000)) return 'History does not name ' + ${JSON.stringify(hash)} + ': ' + document.querySelector('section.page')?.innerText.slice(0, 600);
      await w(3000);
      return 'ok';
    `);
    await shot("vector-history", true);
  } else {
    await refusedForSize("a send from its Vector wallet", said);
    await paidBy(false);
    await shut();
    await send(false);
    await shot("vector-review-main", true);
    await mustLand("vector sign and submit, paid by Main");
    await shot("vector-submit-main");
    await paidBy(true);
    await shut();
  }
  return { shots, failures };
};

/** typed-signer with no DRIVE_RPC: a v2 transaction its key pays, pasted on
 * Review and Sign while the app is on a custom network that does not
 * answer, so that nothing leaves this machine. Review must say it can be
 * handed to another device, and Share with another device must offer it as
 * codes and text (`-share-review`, `-share-transaction`). Signed here by
 * the key and Main, without a node (`-share-signed`), Share's Signatures
 * must hand the key's signature over as its ML-DSA-44 entry, a code of its
 * own (`-share-signatures`). */
const typedShare = async ({ name, step, tall }) => {
  await step("share network", `
    nav(t.settingsNav).click();
    const select = await until(() => [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === t.customRpc)));
    if (!select) return 'no cluster select';
    select.value = t.customRpc;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    const url = await until(() => field(t.rpcUrl)?.querySelector('input'));
    if (!url) return 'no ' + t.rpcUrl + ' field';
    type(url, t.deadRpc);
    await w(300);
    button(t.useRpc)?.click();
    await w(1500);
    return 'ok';
  `);
  await step("share pasted", `
    nav(t.signNav).click();
    const box = await until(() => document.querySelector('textarea[placeholder="' + t.paste + '"]'));
    if (!box) return 'no paste box on ' + t.signNav;
    type(box, ${JSON.stringify(TYPED_V2_WIRE)});
    if (!await until(() => document.body.innerText.includes(t.v2), 30000)) return 'not on Review: ' + (document.querySelector('.error')?.innerText ?? buttons());
    await w(2500);
    if (!document.body.innerText.includes(t.handed)) return 'Review does not say: ' + t.handed;
    return 'ok';
  `);
  await tall();
  await shotPage(join(out, `${name}-share-review.png`));
  await resize(VIEW);
  const open = (tab) => step(`share ${tab}`, `
    const share = [...document.querySelectorAll('button')].find((b) => visible(b) && !b.disabled && !b.closest('.modal') && (b.innerText.trim() === t.share || b.title === t.share));
    if (!share) return 'no ' + t.share + ': ' + buttons();
    share.click();
    const dialog = await until(() => document.querySelector('.modal.share'));
    if (!dialog) return 'no share dialog';
    [...dialog.querySelectorAll('.segmented button')].find((b) => visible(b) && b.innerText.trim().startsWith(${JSON.stringify(tab)}))?.click();
    await w(400);
    ${tab === "Signatures" ? "button(t.individual, dialog)?.click(); await w(400);" : ""}
    // The codes are drawn once the payload is made.
    if (!await until(() => dialog.querySelector('svg, canvas, img'), 20000)) return 'no code in the dialog';
    await w(1500);
    const said = dialog.innerText.replace(/\\s+/g, ' ');
    ${tab === "Signatures" ? "if (!said.includes(t.typedEntry)) return 'no code says it carries an ' + t.typedEntry + ': ' + said.slice(0, 600);" : ""}
    return 'ok: ' + said.slice(0, 300);
  `);
  const close = () => run(`${step.pre} const dialog = document.querySelector('.modal.share'); (button('Close', dialog) ?? document.querySelector('.modal-backdrop'))?.click(); await w(500); return 1;`);
  await open(TYPED.shareTabs[0]);
  await shotPage(join(out, `${name}-share-transaction.png`));
  await close();
  // Sign and submit: the node does not answer, so it does not land, and
  // Review keeps what was signed.
  await step("share signed", `
    const sign = [...document.querySelectorAll('button')].find((b) => visible(b) && !b.disabled && !b.closest('nav') && /^Sign( transaction)?( \\(\\d+\\))?( and submit)?$/.test(b.innerText.trim()));
    if (!sign) return 'no Sign: ' + buttons();
    sign.click();
    const rows = () => [...document.querySelectorAll(t.signerRow)];
    const signed = () => rows().length && rows().every((r) => !/not signed|needed from/i.test(r.innerText));
    if (!await until(() => document.querySelector('.submit-progress') || signed(), 90000)) return 'not signed: ' + (document.querySelector('.error')?.innerText ?? buttons());
    if (document.querySelector('.submit-progress')) {
      if (!await until(() => document.body.innerText.includes(t.notLanded) || document.body.innerText.includes(t.landed), 90000)) return 'Submit says nothing: ' + document.querySelector('.submit-progress').innerText.slice(0, 300);
      button(t.back)?.click();
      if (!await until(() => !document.querySelector('.submit-progress'))) return 'no way back to Review: ' + buttons();
    }
    if (!await until(signed, 30000)) return 'not signed: ' + rows().map((r) => r.innerText.replace(/\\s+/g, ' ')).join(' | ');
    await w(1500);
    if (!document.body.innerText.includes(t.signed)) return 'no row says ' + t.signed;
    return 'ok';
  `);
  await tall();
  await shotPage(join(out, `${name}-share-signed.png`));
  await resize(VIEW);
  await open(TYPED.shareTabs[1]);
  await shotPage(join(out, `${name}-share-signatures.png`));
  await close();
};

const typedSignerScreen = async () => {
  const name = "typed-signer";
  const t = JSON.stringify({ ...VECTOR, ...WALLETS, ...REFILL, ...TYPED, settingsOf: undefined });
  const pre = `
    const t = ${t};
    const first = (names, root) => names.map((n) => field(n, root)).find(Boolean);
    const nav = (name) => [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === name);
    const account = () => [...document.querySelectorAll(t.account)].find((a) => a.querySelector(t.accountHead)?.innerText.includes(${JSON.stringify(ACCOUNT)}));
    const own = (row) => [...(row?.querySelectorAll('button') ?? [])].filter((b) => b.closest(t.row) === row);
    // A wallet's line by its chip.
    const rowOf = (chip) => [...(account()?.querySelectorAll(t.row) ?? [])].find((r) => !r.classList.contains('key-line') && r.querySelector(t.rowKind)?.innerText.trim() === chip);
    // An item of the account's +, opened: null when it is not there.
    const item = async (text) => {
      account().querySelector(t.accountHead + ' ' + t.plus)?.click();
      const found = await until(() => [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => k.querySelector(t.kindName)?.innerText.trim() === text), 5000);
      if (!found || found.disabled) { document.querySelector('.pane-menu-backdrop')?.click(); await w(200); return null; }
      return found;
    };
  `;
  const step = async (what, body) => {
    const got = await run(`${pre} ${body}`);
    console.log(`${name} ${what}: ${got}`);
    if (!String(got).startsWith("ok")) {
      await shotPage(join(out, `${name}-failed-${what.replace(/\W+/g, "-")}.png`));
      stop(1);
    }
    return got;
  };
  step.pre = pre;
  /** The page as tall as the list, so a shot holds all of it. */
  const tall = async () => {
    const height = await evaluate(`Math.min(3000, Math.max(900, document.querySelector('section.page')?.scrollHeight + 120 || 0))`);
    await resize({ width: VIEW.width, height });
    await sleep(500);
  };

  // An account of the public test phrase, typed in.
  await step("account", `
    nav(t.walletsNav).click();
    if (!await until(() => button(t.add))) return 'no ' + t.add;
    button(t.add).click();
    const dialog = await until(() => document.querySelector(t.dialog));
    if (!dialog) return 'no dialog';
    button(t.existing, dialog)?.click();
    await w(300);
    button(t.seedKind, dialog.querySelector('.segmented') ?? dialog)?.click();
    if (!await until(() => first(t.phrase, dialog)?.querySelector('textarea'))) return 'no ' + t.phrase + ' field';
    type(first(t.label, dialog).querySelector('input'), ${JSON.stringify(ACCOUNT)});
    type(first(t.phrase, dialog).querySelector('textarea'), ${JSON.stringify(PHRASE)});
    const boxes = await until(() => { const b = dialog.querySelectorAll(t.derived); return b.length >= 1 && b; });
    if (!boxes) return 'no derived accounts';
    if (!boxes[0].checked) boxes[0].click();
    await w(300);
    t.save.map((n) => button(n, dialog)).find(Boolean).click();
    if (!await until(() => !document.querySelector(t.dialog), 30000)) return 'dialog stayed open: ' + (dialog.querySelector('.error')?.innerText ?? buttons());
    await w(1000);
    return 'ok';
  `);
  // The + has one entry for its ML-DSA-44 key, which is its wallet too, and
  // no second one for the wallet.
  await step("plus", `
    account().querySelector(t.accountHead + ' ' + t.plus)?.click();
    const names = await until(() => { const k = [...document.querySelectorAll('.pane-menu-list ' + t.kindName)].map((k) => k.innerText.trim()); return k.length && k; }, 5000);
    if (!names) return 'the + did not open';
    await w(1500);
    const entries = names.filter((n) => n.startsWith(t.key));
    if (entries.length !== 1 || entries[0] !== t.key) return 'not one ' + t.key + ' entry: ' + names.join(', ');
    // Its Vector wallet is offered once the key is here, after the key.
    if (names.includes(t.vector)) return t.vector + ' is offered before its key is here: ' + names.join(', ');
    return 'ok: ' + names.join(', ');
  `);
  await shotPage(join(out, `${name}-plus.png`));
  // Picking it adds nothing yet: the dialog says what it is, and that its
  // format is a proposal.
  await step("ask", `
    const kind = [...document.querySelectorAll('.pane-menu-list ' + t.kind)].find((k) => k.querySelector(t.kindName)?.innerText.trim() === t.key);
    kind.click();
    const ask = await until(() => document.querySelector(t.ask));
    if (!ask) return 'no dialog before it is added';
    await w(600);
    if (rowOf(t.key) || account().querySelector(t.keyLine)) return 'added before the dialog was answered';
    if (!ask.innerText.includes(t.offeredNext)) return 'the dialog does not say: ' + t.offeredNext;
    return ask.innerText.includes(t.proposal) ? 'ok: ' + ask.querySelector('h3').innerText : 'the dialog does not say ' + t.proposal;
  `);
  await shotPage(join(out, `${name}-ask.png`));
  await phoneShot(TYPED.ask, `${name}-ask-phone.png`);
  // Add wallet adds the key and its wallet in one step, and the dialog that
  // offers the key's Vector wallet follows: it names what was added by its
  // address, never by the hash of its key.
  await step("add", `
    button(t.add, document.querySelector(t.ask)).click();
    if (!await until(() => rowOf(t.key), 60000)) return 'not added: ' + (account().querySelector('.error')?.innerText ?? buttons());
    const ask = await until(() => document.querySelector(t.keyAsk), 60000);
    if (!ask) return 'no dialog that offers its Vector wallet';
    await w(1500);
    const address = rowOf(t.key).querySelector('.addr-full code')?.innerText.trim();
    if (!address) return 'its row has no address';
    if (!ask.innerText.replace(/\\s+/g, '').includes(address)) return 'the dialog does not name it by its address ' + address + ': ' + ask.innerText.slice(0, 600);
    if (ask.innerText.includes(t.sha)) return 'the dialog names it by ' + t.sha;
    if (!ask.querySelector('h3').innerText.includes(t.added)) return 'the dialog is titled: ' + ask.querySelector('h3').innerText;
    return 'ok: ' + rowOf(t.key).getAttribute('aria-label') + ' at ' + address;
  `);
  await shotPage(join(out, `${name}-key-ask.png`));
  await phoneShot(VECTOR.keyAsk, `${name}-key-ask-phone.png`);
  await step("not now", `
    button(t.notNow, document.querySelector(t.keyAsk)).click();
    if (!await until(() => !document.querySelector(t.keyAsk))) return 'the dialog stayed open';
    await w(800);
    return rowOf(t.vector) ? 'its Vector wallet was added' : 'ok';
  `);
  // On a public network it cannot act, and says so as every wallet that
  // cannot: a note, no balance, Send disabled. On DRIVE_RPC's it can.
  const row = `
    const row = rowOf(t.key);
    const note = [...row.querySelectorAll(t.noteTip)].find((n) => n.getAttribute('aria-label') === t.note);
    const send = own(row).find((b) => b.classList.contains('wallet-send'));
  `;
  await step("row", `
    ${row}
    if (!note) return 'no note named ' + t.note;
    if (note.getAttribute('data-tip') !== t.noteText) return 'its note says: ' + note.getAttribute('data-tip');
    if (row.querySelector('.balance')) return 'it shows a balance: ' + row.querySelector('.balance').innerText;
    if (!send?.disabled) return 'Send is not disabled';
    if (!send.title.includes(t.cannotSend)) return 'Send says: ' + send.title;
    // The key has no line of its own: its wallet's line, by its address, is it.
    if (account().querySelector(t.keyLine)) return 'a key line: ' + account().querySelector(t.keyLine).getAttribute('aria-label');
    if (account().innerText.includes(t.sha)) return 'the account names a key by ' + t.sha;
    return 'ok';
  `);
  await tall();
  await shotPage(join(out, `${name}-row.png`));
  await step("note", `${row} note.click(); await w(600); return 'ok';`);
  await shotPage(join(out, `${name}-note.png`));
  await run(`${pre} ${row} note.click(); note.blur(); await w(300); return 1;`);
  await phoneShot(WALLETS.account, `${name}-row-phone.png`);
  // What the key's line offered is in its wallet's menu: Copy public key,
  // and Remove, which removes the key with it.
  const menu = `
    const more = own(rowOf(t.key)).find((b) => b.getAttribute('aria-label') === t.menu && visible(b));
    if (!more) return 'no menu on its row';
    more.scrollIntoView({ block: 'center' });
    more.click();
    const items = await until(() => { const i = [...document.querySelectorAll('.pane-menu-list [role=menuitem]')].filter(visible); return i.length && i; }, 3000);
    if (!items) return 'its menu did not open';
    await w(400);
    const copy = items.find((i) => i.innerText.trim() === t.copyKey);
    const remove = items.find((i) => i.innerText.trim() === t.remove);
    const shut = async () => { document.querySelector('.pane-menu-backdrop')?.click(); await w(300); };
  `;
  await step("menu", `
    ${menu}
    if (!copy || copy.disabled) return 'no ' + t.copyKey + ' in: ' + items.map((i) => i.innerText.trim()).join(' / ');
    if (!remove || remove.disabled) return 'no ' + t.remove + ' to press in: ' + items.map((i) => i.innerText.trim()).join(' / ');
    return 'ok: ' + items.map((i) => i.innerText.trim()).join(' / ');
  `);
  await shotPage(join(out, `${name}-menu.png`));
  // Remove says it removes the key too. Left.
  await step("remove asks", `
    const remove = [...document.querySelectorAll('.pane-menu-list [role=menuitem]')].find((i) => visible(i) && i.innerText.trim() === t.remove);
    remove.click();
    const confirm = await until(() => [...document.querySelectorAll('.modal')].find((m) => m.querySelector('h3')?.innerText.startsWith('Remove')));
    if (!confirm) return 'no confirmation';
    await w(500);
    const said = confirm.innerText;
    const left = async () => { button(t.cancel, confirm)?.click(); await until(() => !document.querySelector('.modal')); await w(300); };
    if (!said.includes(t.removesKey)) { await left(); return 'the confirmation does not say: ' + t.removesKey + ': ' + said.slice(0, 400); }
    return 'ok';
  `);
  await shotPage(join(out, `${name}-remove.png`));
  await step("remove left", `
    const confirm = [...document.querySelectorAll('.modal')].find((m) => m.querySelector('h3')?.innerText.startsWith('Remove'));
    button(t.cancel, confirm)?.click();
    if (!await until(() => !document.querySelector('.modal'))) return 'the confirmation stayed open';
    await w(300);
    return rowOf(t.key) ? 'ok' : 'the wallet is gone';
  `);
  // Its Settings: its scheme, address, bump, hash and sizes, and the network.
  await step("settings", `
    ${row}
    const gear = own(row).find((b) => (b.getAttribute('aria-label') ?? '').startsWith('Settings of') && visible(b));
    if (!gear) return 'no Settings on its row';
    gear.click();
    const facts = await until(() => document.querySelector('.wallet-dialog ' + t.facts));
    if (!facts) return 'no facts in its Settings';
    await w(800);
    const said = document.querySelector('.wallet-dialog').innerText;
    for (const needed of ['Scheme', 'Address', 'Bump', '1,312 byte public key, 2,420 byte signatures', '8,192 bytes', t.noteText, 'proposal']) {
      if (!said.includes(needed)) return 'its Settings do not say: ' + needed;
    }
    if (said.includes('SHA-256')) return 'its Settings name it by SHA-256';
    return 'ok';
  `);
  await shotPage(join(out, `${name}-settings.png`));
  await phoneShot(".modal.wallet-dialog-modal", `${name}-settings-phone.png`);
  await step("settings closed", `button(t.cancel, document.querySelector('.wallet-dialog'))?.click(); await until(() => !document.querySelector('.wallet-dialog')); await w(400); return 'ok';`);
  // The same key's Vector wallet, beside it: one key, two wallets, two
  // addresses, and still no line for the key. While its Vector wallet is
  // here the key's own wallet cannot be removed, and says which is in the way.
  await step("vector", `
    const kind = await item(t.vector);
    if (!kind) return 'no ' + t.vector + ' in the +';
    kind.click();
    if (!await until(() => rowOf(t.vector), 60000)) return 'not added: ' + (account().querySelector('.error')?.innerText ?? buttons());
    await notNowInit();
    await w(1500);
    const a = rowOf(t.key).querySelector('.addr-full code')?.innerText.trim();
    const b = rowOf(t.vector).querySelector('.addr-full code')?.innerText.trim();
    if (!a || a === b) return 'the two wallets share an address: ' + a;
    if (account().querySelector(t.keyLine)) return 'a key line: ' + account().querySelector(t.keyLine).getAttribute('aria-label');
    if (account().innerText.includes(t.sha)) return 'the account names a key by ' + t.sha;
    return 'ok: ' + a + ' and ' + b;
  `);
  await step("remove blocked", `
    ${menu}
    const title = remove?.getAttribute('title') ?? '';
    await shut();
    if (!remove) return 'no ' + t.remove + ' in its menu';
    if (!remove.disabled) return t.remove + ' is not disabled beside its Vector wallet';
    return title.includes(t.removeFirst) ? 'ok: ' + title : t.remove + ' says: ' + title;
  `);
  await tall();
  await shotPage(join(out, `${name}-with-vector.png`));
  await phoneShot(WALLETS.account, `${name}-with-vector-phone.png`);
  await resize(VIEW);
  if (!rpcUrl) {
    console.log(`${name}: a network that takes it not driven (no DRIVE_RPC)`);
    await typedShare({ name, step, tall });
    console.log(`${name}: ${name}-plus, ${name}-ask, ${name}-ask-phone, ${name}-key-ask, ${name}-key-ask-phone, ${name}-row, ${name}-note, ${name}-row-phone, ${name}-menu, ${name}-remove, ${name}-settings, ${name}-settings-phone, ${name}-with-vector, ${name}-with-vector-phone, ${name}-share-review, ${name}-share-transaction, ${name}-share-signed, ${name}-share-signatures`);
    return;
  }
  // DRIVE_RPC as the cluster, as a person sets it: a custom network, where
  // the wallet has no note, shows its balance and can send.
  await step("custom network", `
    nav(t.settingsNav).click();
    const select = await until(() => [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === t.customRpc)));
    if (!select) return 'no cluster select';
    select.value = t.customRpc;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    const url = await until(() => field(t.rpcUrl)?.querySelector('input'));
    if (!url) return 'no ' + t.rpcUrl + ' field';
    type(url, ${JSON.stringify(rpcUrl)});
    await w(300);
    button(t.useRpc)?.click();
    await w(2000);
    nav(t.walletsNav).click();
    if (!await until(() => rowOf(t.key))) return 'no row';
    await w(1500);
    return 'ok: ' + rowOf(t.key).querySelector('.addr-full code')?.innerText.trim();
  `);
  // Named with `developer-idls`, in an app started with developer settings:
  // devnet's IDLs explain what this network has none for, the Vector
  // programs' instructions among them.
  const developer = !["", "0", "false"].includes((process.env.AIRLOCK_DEVELOPER_SETTINGS ?? "").trim().toLowerCase());
  if (chosen.includes("developer-idls") && developer) {
    await step("IDLs from Devnet", `
      nav(t.settingsNav).click();
      const card = () => [...document.querySelectorAll('.card')].find((c) => c.querySelector('h3')?.innerText.trim() === 'Developer');
      if (!await until(card)) return 'no Developer section';
      const select = field('IDLs from', card())?.querySelector('select');
      if (!select) return 'no IDLs from select';
      select.value = 'devnet';
      select.dispatchEvent(new Event('change', { bubbles: true }));
      if (!await until(() => card().innerText.includes('Transactions are explained with the IDLs of Devnet'), 5000)) return 'the section does not say so: ' + card().innerText;
      nav(t.walletsNav).click();
      if (!await until(() => rowOf(t.key))) return 'no row';
      return 'ok';
    `);
  }
  const address = (await run(`${pre} return rowOf(t.key).querySelector('.addr-full code')?.innerText.trim();`)) ?? "";
  if (!(await airdrop(address, 2))) {
    console.error(`${name}: no airdrop from ${rpcUrl}`);
    stop(1);
  }
  await step("row on a custom network", `
    nav(t.settingsNav).click();
    await w(500);
    nav(t.walletsNav).click();
    const ready = await until(() => { const r = rowOf(t.key); return r?.querySelector('.balance') && r; }, 40000);
    if (!ready) return 'no balance on its row';
    ${row}
    if (note) return 'it still has its note';
    if (!send || send.disabled) return 'Send is disabled';
    return 'ok: ' + row.querySelector('.balance').innerText;
  `);
  await tall();
  await shotPage(join(out, `${name}-custom-row.png`));
  await resize(VIEW);
  // A send it pays for itself: a v2 transaction on Review and Sign.
  await step("send", `
    ${row}
    send.click();
    const to = await until(() => modal() && field(t.to, modal())?.querySelector('input'), 20000);
    if (!to) return 'no ' + t.to + ' field';
    type(to, ${JSON.stringify(b58encode(payer))});
    await w(500);
    to.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    to.blur();
    await w(500);
    type(field(t.amount, modal())?.querySelector('input'), '0.01');
    await w(500);
    button(t.review, modal())?.click();
    if (!await until(() => document.body.innerText.includes(t.reviewed), 60000)) return 'not on Review: ' + (modal()?.querySelector('.error')?.innerText ?? buttons());
    await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
    await w(2500);
    if (!document.body.innerText.includes(t.v2)) return 'Review does not say ' + t.v2;
    // What names it is the hash of its message, there before anyone signs.
    const id = document.querySelector(t.hashValue)?.innerText.trim() ?? '';
    if (!document.body.innerText.includes(t.hash) || !/^[0-9a-f]{64}$/.test(id)) return 'Review does not name it by its ' + t.hash + ': ' + id;
    return 'ok: ' + id;
  `);
  await tall();
  await shotPage(join(out, `${name}-review.png`));
  /** Sign what is on Review and Sign with this device's keys and submit it,
   * once: what Submit shows, "ok: landed: " and its id, "ok: refused by
   * the node: " or "ok: too large for the node: " and the node's words.
   * `v2`: it is named by its message hash, as a v2 transaction is. */
  const signAndSubmit = (what, v2 = true) => step(what, `
    let sent = false;
    for (let i = 0; i < 80; i++) {
      const said = document.body.innerText;
      const why = () => (document.querySelector('.submit-progress .error')?.innerText ?? '').replace(/\\s+/g, ' ').trim();
      if (said.includes(t.landed)) return ${JSON.stringify(v2)} === (document.querySelector(t.sentHash)?.innerText.trim() === t.hash) ? 'ok: landed: ' + document.querySelector(t.sentId)?.innerText.trim() : 'it landed, and Submit ' + (${JSON.stringify(v2)} ? 'does not name' : 'names') + ' it by its ' + t.hash;
      if (said.includes('It landed, and failed.')) return 'it landed, and failed: ' + why();
      if (said.includes(t.notLanded)) return said.includes(t.refused) ? 'ok: refused by the node: ' + why() : said.includes(t.tooLarge) ? 'ok: too large for the node: ' + why() : 'it did not land: ' + why();
      const enabled = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.disabled && !b.closest('nav'));
      const submit = enabled.find((b) => b.innerText.trim() === t.submit);
      const sign = enabled.find((b) => /^Sign( transaction| authorization)?( and submit)?( \\(\\d+\\))?$/.test(b.innerText.trim()));
      // Sent once only: on a node that takes it, a second Submit while the
      // first is waited for is answered "already processed".
      const press = sent ? null : (submit ?? sign);
      press?.click();
      if (press && (press === submit || /and submit/.test(press.innerText))) sent = true;
      await w(1500);
    }
    return 'Submit said neither ' + t.landed + ' nor ' + t.notLanded + ' | ' + (document.querySelector('.error')?.innerText ?? '') + ' | ' + buttons();
  `);
  // Its key signs it here, and it is sent to DRIVE_RPC's node as its bytes.
  // A node that takes v2 transactions lands it, and Submit names it by its
  // message hash. solana-test-validator does not read one yet: it refuses
  // it, and Submit says that the node does not take them, in its own words.
  const sent = await signAndSubmit("sign and submit");
  await shotPage(join(out, `${name}-submit.png`));
  const shots = `${name}-plus, ${name}-ask, ${name}-ask-phone, ${name}-key-ask, ${name}-key-ask-phone, ${name}-row, ${name}-note, ${name}-row-phone, ${name}-menu, ${name}-remove, ${name}-settings, ${name}-settings-phone, ${name}-with-vector, ${name}-with-vector-phone, ${name}-custom-row, ${name}-review, ${name}-submit`;
  if (String(sent).startsWith("ok: landed")) {
    await landedOnNode(name, sent);
    const more = await typedPaysForVector({ name, step, signAndSubmit, tall });
    console.log(`${name}: ${shots}, ${more.shots.map((shot) => `${name}-${shot}`).join(", ")}`);
    // What the key's own wallet was to pay for and the node did not take.
    for (const failure of more.failures) console.error(`${name}: ${failure}`);
    if (more.failures.length) stop(1);
    return;
  }
  // Refused: back on Review its signature is in, and says how long it is.
  await step("signed", `
    button(t.back)?.click();
    await w(1000);
    const chip = [...document.querySelectorAll('.signer-row .chip')].map((c) => c.innerText.trim());
    return chip.includes(t.key) && chip.includes(t.signed) ? 'ok: ' + chip.join(', ') : 'its row says: ' + chip.join(', ');
  `);
  await shotPage(join(out, `${name}-signed.png`));
  // Inspect: the format, and its size against what a v2 transaction holds.
  await step("inspect", `
    button(t.inspect)?.click();
    await w(1500);
    return document.body.innerText.includes(t.size) ? 'ok' : 'Inspect does not say ' + t.size;
  `);
  await tall();
  await shotPage(join(out, `${name}-inspect.png`));
  await resize(VIEW);
  console.log(`${name}: ${shots}, ${name}-signed, ${name}-inspect`);
};

if (!signing.length) {
  if (chosen.includes("wallets")) {
    await walletsScreen();
    await shareDialogs();
  }
  if (chosen.includes("add-wallet")) await addWalletScreen();
  if (chosen.includes("vector-close")) await vectorCloseScreen();
  if (chosen.includes("vector-migrate")) await vectorMigrateScreen();
  if (chosen.includes("other-paths")) await otherPathsScreen();
  if (chosen.includes("sub-accounts")) await subAccountsScreen();
  if (chosen.includes("fee-refill")) await feeRefillScreen();
  if (chosen.includes("init-ask")) await initAskScreen();
  if (chosen.includes("xmss-restored")) await xmssRestoredScreen();
  if (chosen.includes("rename")) await renameScreen();
  if (chosen.includes("dialogs")) await dialogsScreen();
  if (chosen.includes("typed-signer")) await typedSignerScreen();
  // `offered` sends its requests through bridge-host, started below.
  if (!chosen.includes("offered")) stop(0);
}

// ---- bridge-host ----

// What `developer-idls` reads: Settings' Developer section, which only an
// app started with AIRLOCK_DEVELOPER_SETTINGS has, and the note Review and
// Sign gives above instructions another network's IDLs put in words.
const DEVELOPER = {
  variable: "AIRLOCK_DEVELOPER_SETTINGS",
  settingsNav: "Settings",
  card: "Developer", // the section's h3
  idlsFrom: "IDLs from", // its select
  devnet: "devnet", // the select's value for Devnet
  says: "Transactions are explained with the IDLs of Devnet", // the section, once chosen
  customRpc: "custom", // the cluster select's value
  rpcUrl: "RPC URL", // field
  useRpc: "Use this RPC",
  note: ".borrowed-idls", // the note above the instructions
  noteSays: "the IDLs of Devnet",
  chip: "Devnet IDL", // on each instruction devnet's IDL words
};
/** Whether the app was started with developer settings on, as it reads it. */
const developerOn = !["", "0", "false"].includes((process.env[DEVELOPER.variable] ?? "").trim().toLowerCase());
// Set once Devnet is chosen under IDLs from on DRIVE_RPC's network.
let borrowingIdls = false;
const developerIdlsScreen = async () => {
  const name = "developer-idls";
  const pre = `const t = ${JSON.stringify(DEVELOPER)};
    const card = () => [...document.querySelectorAll('.card')].find((c) => c.querySelector('h3')?.innerText.trim() === t.card);`;
  const must = async (what, said) => {
    if (!String(said).startsWith("ok")) {
      console.error(`${name}: ${what}: ${said}`);
      await shotPage(join(out, `${name}-failed.png`));
      stop(1);
    }
  };
  await resize(VIEW);
  const section = await run(`
    ${pre}
    const nav = [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === t.settingsNav);
    if (!nav) return 'no ' + t.settingsNav + ': ' + buttons();
    nav.click();
    if (!await until(() => [...document.querySelectorAll('select')].some((s) => [...s.options].some((o) => o.value === t.customRpc)))) return 'no cluster select';
    await w(500);
    return card() ? 'section' : 'no section';
  `);
  await shotPage(join(out, `${name}-settings.png`));
  // The end of the page, where the section is when there is one.
  await run(`const cards = document.querySelectorAll('.card'); cards[cards.length - 1]?.scrollIntoView({ block: 'end' }); await w(400); return 1;`);
  await shotPage(join(out, `${name}-settings-end.png`));
  if (section !== (developerOn ? "section" : "no section")) {
    console.error(`${name}: ${DEVELOPER.variable} is ${developerOn ? "on" : "off"}, and Settings has ${section}`);
    stop(1);
  }
  console.log(`${name}: ${DEVELOPER.variable} ${developerOn ? "on" : "off"}, Settings has ${section}`);
  if (!rpcUrl) {
    console.log(`${name}: ${name}-settings, ${name}-settings-end (no DRIVE_RPC: the app stays on devnet, where devnet's IDLs are its own)`);
    return;
  }
  // DRIVE_RPC as the cluster, as a person sets it: a custom network, which
  // ships no IDL of the Vector programs.
  await must("custom network", await run(`
    ${pre}
    const select = [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === t.customRpc));
    select.value = t.customRpc;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    const url = await until(() => field(t.rpcUrl)?.querySelector('input'));
    if (!url) return 'no ' + t.rpcUrl + ' field';
    type(url, ${JSON.stringify(rpcUrl)});
    await w(300);
    button(t.useRpc)?.click();
    await w(2000);
    return 'ok';
  `));
  // The requests that follow name a blockhash of that node.
  try {
    const res = await fetch(rpcUrl, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getLatestBlockhash", params: [{ commitment: "finalized" }] }),
    });
    blockhash = b58decode((await res.json()).result.value.blockhash);
  } catch {
    console.error(`${name}: no blockhash from ${rpcUrl}`);
    stop(1);
  }
  if (!developerOn) {
    console.log(`${name}: ${name}-settings, ${name}-settings-end (on ${rpcUrl}, with this network's own IDLs)`);
    return;
  }
  await must("IDLs from", await run(`
    ${pre}
    const select = field(t.idlsFrom, card())?.querySelector('select');
    if (!select) return 'no ' + t.idlsFrom + ' select';
    if (select.value !== 'here') return 'starts on ' + select.value;
    select.value = t.devnet;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    if (!await until(() => card().innerText.includes(t.says), 5000)) return 'the section does not say "' + t.says + '": ' + card().innerText;
    card().scrollIntoView({ block: 'center' });
    await w(400);
    return 'ok';
  `));
  await shotPage(join(out, `${name}-section.png`));
  borrowingIdls = true;
  console.log(`${name}: ${name}-settings, ${name}-settings-end, ${name}-section (on ${rpcUrl}, IDLs from Devnet)`);
};

host = spawn(exe("bridge-host"), [], { env, stdio: ["pipe", "pipe", "ignore"] });
let buffer = Buffer.alloc(0);
const replies = [];
host.stdout.on("data", (d) => {
  buffer = Buffer.concat([buffer, d]);
  while (buffer.length >= 4) {
    const len = buffer.readUInt32LE(0);
    if (buffer.length < 4 + len) break;
    replies.push(JSON.parse(buffer.subarray(4, 4 + len).toString("utf8")));
    buffer = buffer.subarray(4 + len);
  }
});
// A native messaging frame: a 32-bit little-endian length, then the JSON.
const frame = (obj) => {
  const body = Buffer.from(JSON.stringify(obj));
  const head = Buffer.alloc(4);
  head.writeUInt32LE(body.length);
  host.stdin.write(Buffer.concat([head, body]));
};
const replyTo = async (id, ms = 20000) => {
  for (let t = 0; t < ms; t += 100) {
    const reply = replies.find((r) => r.id === id);
    if (reply) return reply;
    await sleep(100);
  }
  return null;
};
frame({ v: 1, id: "status-1", method: "status" });
if ((await replyTo("status-1"))?.result?.role !== "desktop") {
  console.error("bridge-host does not reach the app");
  stop(1);
}

if (chosen.includes("offered")) {
  await offeredScreen();
  if (!signing.length) stop(0);
  // It took long enough for the blockhash taken at the start to expire.
  blockhash = await latestBlockhash("devnet");
}

if (chosen.includes("developer-idls")) {
  await developerIdlsScreen();
  if (!signing.length) stop(0);
}

// ---- connect ----

// A site signs only for accounts it was given, so every scenario starts here.
// The modal opens with the current wallet ticked.
frame({
  v: 1, id: "connect-1", origin: "https://drive.example", method: "connect",
  expiresAt: Math.floor(Date.now() / 1000) + 600, params: {},
});
const connectState = await run(`
  if (!await until(() => document.querySelector('.modal.request'))) return 'no modal';
  await w(800);
  return [...document.querySelectorAll('.modal.request .btn-row button')].filter(visible).map((b) => b.innerText.trim()).join(', ');
`);
console.log(`connect: ${connectState}`);
if (connectState === "no modal") stop(1);

// ---- requests ----

/** Screenshot the request modal, scrolled to its top. */
const shotModal = async (path) => {
  const r = await evaluate(`(() => { const m = document.querySelector('.modal.request'); m.scrollTop = 0; const b = m.getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height }; })()`);
  writeFileSync(path, await capture({ x: r.x - 8, y: r.y - 8, width: r.w + 16, height: r.h + 16 }));
};

await shotModal(join(out, "connect.png"));
await run(`button('Approve')?.click(); await w(800); return 1;`);
if (!(await replyTo("connect-1", 5000))?.result?.accounts?.length) {
  console.error("the site did not connect");
  stop(1);
}

/** Switch the app to mainnet in Settings, and take a mainnet blockhash. */
let mainnet = false;
const useMainnet = async () => {
  const state = await run(`
    const nav = [...document.querySelectorAll('nav.nav button')].find((b) => b.innerText.trim() === 'Settings');
    if (!nav) return 'no Settings in ' + buttons();
    nav.click();
    const select = await until(() => [...document.querySelectorAll('select')].find((s) => [...s.options].some((o) => o.value === 'mainnet-beta')));
    if (!select) return 'no cluster select';
    select.value = 'mainnet-beta';
    select.dispatchEvent(new Event('change', { bubbles: true }));
    await w(2000);
    return select.value;
  `);
  if (state !== "mainnet-beta") {
    console.error(`mainnet: ${state}`);
    stop(1);
  }
  mainnetBlockhash = await latestBlockhash("mainnet-beta");
  mainnet = true;
};

let n = 0;
for (const name of signing) {
  const id = `${(++n).toString(16).padStart(4, "a")}-${name}`;
  if (onMainnet.has(name) && !mainnet) await useMainnet();
  frame({
    v: 1, id, origin: "https://drive.example", method: "signTransaction",
    expiresAt: Math.floor(Date.now() / 1000) + 600,
    params: {
      transactions: scenarios[name]().map((wire) => ({
        account: b58encode(payer),
        transaction: wire.toString("base64"),
        chain: onMainnet.has(name) ? "solana:mainnet" : "solana:devnet",
      })),
    },
  });
  // Ready once Review is enabled and no IDL is still being looked up on chain.
  const state = await run(`
    if (!await until(() => document.querySelector('.modal.request'))) return 'no modal';
    await until(() => { const b = button('Review'); return b && !b.disabled; }, 30000);
    await until(() => !document.body.innerText.includes('Looking for the IDLs'), 30000);
    await w(1500);
    // Sign arms a moment after the request is ready, again after the accounts
    // a sentence reads come in. One that stays disabled is shown as it is.
    await until(() => ![...document.querySelectorAll('.modal.request .btn-row button')].some((b) => visible(b) && b.disabled), 5000);
    return [...document.querySelectorAll('.modal.request .btn-row button')].filter(visible)
      .map((b) => b.innerText.trim() + (b.className ? ' [' + b.className + ']' : '') + (b.disabled ? ' (disabled)' : ''))
      .join(', ');
  `);
  console.log(`${name}: ${state}`);
  if (state !== "no modal") await shotModal(join(out, `${name}.png`));
  if (state !== "no modal" && process.env.DRIVE_REVIEW) {
    // The same request on Review and Sign, whose own Reject answers the site.
    await run(`button('Review', document.querySelector('.modal.request'))?.click(); await until(() => !document.querySelector('.modal.request')); await w(2500); return 1;`);
    await shotPage(join(out, `${name}-review.png`));
    if (chosen.includes("developer-idls")) {
      // The note is there exactly when devnet's IDL words an instruction.
      const read = await run(`
        const t = ${JSON.stringify(DEVELOPER)};
        const note = document.querySelector(t.note)?.innerText ?? '';
        const marked = [...document.querySelectorAll('.ix-origin')].filter((c) => c.innerText.trim() === t.chip).length;
        const raw = [...document.querySelectorAll('.ix-card')].filter((c) => /No IDL/.test(c.innerText)).length;
        return JSON.stringify({ note, marked, raw });
      `);
      const { note, marked, raw } = JSON.parse(read);
      console.log(`${name}: Review and Sign: ${marked} instruction(s) marked "${DEVELOPER.chip}", ${raw} with no IDL, note: ${note ? `"${note}"` : "none"}`);
      if (borrowingIdls ? !(marked > 0 && note.includes(DEVELOPER.noteSays)) : marked > 0 || note) {
        console.error(`${name}: ${borrowingIdls ? "devnet's IDLs are chosen, and Review and Sign does not say so" : "nothing is borrowed, and Review and Sign says something is"}`);
        stop(1);
      }
    }
    // And its Inspect view, each instruction with what its IDL shows, then
    // with Detailed chosen, everything: as many shots as its cards take, the
    // first from the first card. A build from before Detailed has one view.
    const inspectShots = async (suffix) => {
      const pages = await run(`
        const cards = [...document.querySelectorAll('.ix-card')];
        if (!cards.length) return 0;
        const top = cards[0].getBoundingClientRect().top;
        const bottom = cards[cards.length - 1].getBoundingClientRect().bottom;
        return Math.min(6, Math.max(1, Math.ceil((bottom - top) / (innerHeight - 160))));
      `);
      for (let page = 0; page < pages; page++) {
        await run(`
          const card = document.querySelector('.ix-card');
          card.scrollIntoView({ block: 'start' });
          let scroller = card.parentElement;
          while (scroller && scroller.scrollHeight <= scroller.clientHeight + 1) scroller = scroller.parentElement;
          (scroller ?? document.scrollingElement).scrollBy(0, ${page} * (innerHeight - 160) - 70);
          await w(400);
          return 1;
        `);
        await shotPage(join(out, `${name}-${suffix}${page ? `-${page + 1}` : ""}.png`));
      }
    };
    if (await run(`const tab = button('Inspect'); tab?.click(); await w(1200); return !!tab;`)) {
      await inspectShots("inspect");
      // Its first byte string longer than its card's one line, written in
      // hex with the card pulled taller, as its corner does, then put back.
      const pickFormat = `const pickFormat = (card, format) => {
        const menu = card.querySelector('select.byte-format');
        menu.value = format;
        menu.dispatchEvent(new Event('change', { bubbles: true }));
      };`;
      const opened = await run(`
        ${pickFormat}
        const long = (card) => { const v = card.querySelector('.byte-value'); return v.scrollHeight > v.clientHeight + 1; };
        const bytes = [...document.querySelectorAll('.byte-string')].find(long);
        if (!bytes) return false;
        pickFormat(bytes, 'hex');
        bytes.style.height = '14rem';
        await w(400);
        bytes.scrollIntoView({ block: 'start' });
        (document.scrollingElement ?? document.body).scrollBy(0, -120);
        await w(300);
        return true;
      `);
      if (opened) {
        await shotPage(join(out, `${name}-inspect-bytes.png`));
        await run(`
          ${pickFormat}
          const bytes = [...document.querySelectorAll('.byte-string')].find((f) => f.style.height);
          if (bytes) {
            bytes.style.height = '';
            pickFormat(bytes, 'base64');
          }
          await w(300);
          return 1;
        `);
      }
      if (await run(`const tab = button('Detailed'); tab?.click(); await w(600); return !!tab;`)) {
        await inspectShots("inspect-detailed");
        await run(`button('Concise')?.click(); await w(300); return 1;`);
      }
    }
    // Back on Summary, which the next request's Review opens on.
    await run(`button('Summary')?.click(); await w(300); return 1;`);
  }
  await run(`button('Reject')?.click(); await w(800); return 1;`);
  const reply = await replyTo(id, 5000);
  if (reply?.error?.code !== "rejected") console.log(`${name}: reply ${JSON.stringify(reply)}`);
}
if (chosen.includes("wallets")) {
  await walletsScreen();
  await shareDialogs();
}
if (chosen.includes("add-wallet")) await addWalletScreen();
if (chosen.includes("vector-close")) await vectorCloseScreen();
if (chosen.includes("vector-migrate")) await vectorMigrateScreen();
if (chosen.includes("other-paths")) await otherPathsScreen();
stop(0);
