// Downloads the on-chain programs that crates/flow-tests runs transactions against.
//
//   node scripts/fetch-programs.mjs            download what is missing, check every hash
//   node scripts/fetch-programs.mjs --print    download from the cluster and print the hashes found
//
// The binaries are read from devnet, or from mainnet for a program whose
// devnet build differs from the one its IDL describes, and are not kept in
// this repository: the Squads programs are AGPL-3.0, and the signer programs
// are still changing. Each is pinned by SHA-256 below. A program that was
// upgraded on its network fails the check until its hash is updated here on
// purpose.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const RPC = {
  devnet: process.env.AIRLOCK_PROGRAMS_RPC ?? "https://api.devnet.solana.com",
  mainnet: process.env.AIRLOCK_PROGRAMS_MAINNET_RPC ?? "https://api.mainnet-beta.solana.com",
};
const OUT = join(dirname(fileURLToPath(import.meta.url)), "..", "crates", "flow-tests", "programs");

/** Bytes before the program in an upgradeable loader's program data account. */
const PROGRAM_DATA_HEADER = 45;

export const PROGRAMS = [
  {
    file: "ed25519_signer.so",
    address: "EdSigVfK1DkeMrjFNDMjwfQaJPhPTtX7jW8uPv3oKEgN",
    sha256: "4824c901ee53e6658024a6cc89aec92e8d29608f315f835a640e11039637c80b",
  },
  {
    file: "message_executor.so",
    address: "ExecxgyHYsAXB4c5dZodV1zJZ9hqfsDCYkRDRATrpkFR",
    sha256: "276692a010a2f04aa4d540cf8c0f0f74d64d821d72f826f9964782ec2d190344",
  },
  {
    file: "nonce.so",
    address: "Noncediea1fH12usShuQAz28UhgAeuE5Maf32LsMUQB",
    sha256: "095be5b6bcdf10003db710558a765221dd442a3a13aa7d62747d82871f60d3f7",
  },
  {
    file: "squads_multisig.so",
    address: "SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf",
    sha256: "97fb2a5c08e5df5e862d8354ac5b97d3587117f98c4457754ca12e30bef0664d",
  },
  {
    file: "squads_smart_account.so",
    address: "SMRTzfY6DfH5ik3TKiyLFfXexV8uSG3d2UksSCYdunG",
    sha256: "456e8deeddccabde0d143cf18111fbb17bf00db03074569ade1997f46a25db2c",
  },
  // Our deployment of the Vector program and its five verifier programs:
  // github.com/tiago18c/vector, branch airlock/adapter, at c196ab8. Each
  // deployed build is byte for byte the fork's target/deploy build. See
  // docs/vector-fork.md.
  {
    file: "vector.so",
    address: "DbtwJUKgyCDmYds6k1137Pq28hX9g12LtfCWLkDHAzib",
    sha256: "c7d9d03960f3a03a084e4ba39ecb1d8b98a1a55f9808f05fb210338840368f76",
  },
  {
    file: "vector_ed25519.so",
    address: "HDNyTFV8Z7UKeyDiYbPGtcZu6GcpnXyhVvgDJ3tdvnEM",
    sha256: "41e9ce5d09f1294b91752942cb97e1065c481dd7c44f543d6d0915b68786808c",
  },
  {
    file: "vector_falcon512.so",
    address: "BaBGKiGZxNxfSfeRTFHyYWh15m11bqEj4Dj6eRhhFqfU",
    sha256: "d3e0ce7db351547fab18deead3cd46014b67d259ef5376bd5b38a4fc535e153b",
  },
  {
    file: "vector_mldsa44.so",
    address: "6LoEpAAt7gL7o3QznFTBeCSAhMLWWhUShPsfvy1QjhFh",
    sha256: "d6a225f3400a90dfbf02149a7144aae3e1cd815c4918500ffceeb76fa242c54a",
  },
  {
    file: "vector_winternitz.so",
    address: "4eXpvxRmPvGYrnMaLTvtr5jX4YNNTeqgMGqjwtBqwZvc",
    sha256: "353e65ca16b5d3f1140525de20d72117c222a5db170166cacd93048c13d07045",
  },
  {
    file: "vector_xmss.so",
    address: "8g1iFffdk1rijdWT6dCTbnAdzB3FSc3bzeLAiUKcTrEp",
    sha256: "450fc98a2c4423e4c2a3260ab0ea3d61c59aecdfd3e9e0ca06e5a464924b2ae3",
  },
  {
    // The Squads clear signing program: github.com/tiago18c/squads-cs-poc,
    // the build of babe507 (branch assert-program-deploy-slot), which targets
    // the Vector program at DbtwJU…, deployed on 2026-12-11 (slot 531951820).
    // Deployed on devnet only.
    file: "squads_clear_signing.so",
    address: "7xs3LhQjKoCGfXm2qst7LUhismrG1bGxz5Jw6AHij7eu",
    sha256: "46f6e276cc3de4885f6824860c1c78ecd832c7b3cb23161fc7e06963d5d7e78f",
  },
  {
    // The program-metadata program, which keeps programs' IDLs:
    // github.com/solana-program/program-metadata.
    file: "program_metadata.so",
    address: "ProgM6JCCvbYkfKqJYHePx4xxSUSqJp7rh8Lyv7nk7S",
    sha256: "879f5bf7653cda05305a013c2e05b2463abfcc0c8e9b823eef238a027b63c05e",
  },
  {
    // OtterSec's verify program, where solana-verify records the repository
    // and commit a program is built from.
    file: "otter_verify.so",
    address: "verifycLy8mB96wd9wqq3WDXQwM4oU6r42Th37Db9fC",
    sha256: "b501789b71bb383556f7c1cc7a01e51ae9bb4111bf14e4dec9f09b18e506307a",
  },
  {
    // Metaplex Core. Devnet runs the code mainnet does.
    file: "mpl_core.so",
    address: "CoREENxT6tW1HoK8ypY1SxRMZTcVPm7R94rH4PZNhX7d",
    sha256: "7e033fd24ce189d9e7dc2600152c6c88ce80d662deeeb7ecc64f0c8437867cf7",
  },
  {
    // Metaplex Bubblegum, compressed NFTs. Devnet runs the code mainnet does.
    file: "mpl_bubblegum.so",
    address: "BGUMAp9Gq7iTEuizy4pqaxsTyUCBK68MDfK752saRPUY",
    sha256: "6f189a058ce8a21ce1849e0f768853e9601da1edbfaad2248f4b3b7452dc7b06",
  },
  {
    // MPL Account Compression, the merkle trees of Bubblegum's version 2.
    file: "mpl_account_compression.so",
    address: "mcmt6YrQEMKw8Mw43FmpRLmf7BqRnFMKmAcbxE3xkAW",
    sha256: "3586e2852ea61311611e3941bb3af037aaf495b2f38503049b40b89065226fd4",
  },
  {
    // MPL Noop, which Bubblegum's version 2 records its leaves through.
    file: "mpl_noop.so",
    address: "mnoopTCrg4p8ry25e4bcWA9XZjbNjMTfgYVGGEdRsf3",
    sha256: "10d275edf5a3181eb4ac187c07d37efd0279c7a6fe0cb222b1ac97804bc14b8b",
  },
  {
    // Raydium's constant-product pools, the devnet deployment.
    file: "raydium_cp_swap.so",
    address: "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb",
    sha256: "30a9273dda17d7b3513889af1dab1185d9facc4756a6edf36c42f30ba228d8d1",
  },
  {
    // Orca's Whirlpool pools, the devnet deployment.
    file: "orca_whirlpool.so",
    address: "whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc",
    sha256: "219b75e84661e6011dd12f7dbfc9e06357c45751f7d4641fc8bddd3bf829d3c4",
  },
  {
    // Metaplex Token Metadata, frozen since its deploy of 2025-11-17. Devnet
    // runs another build.
    file: "mpl_token_metadata.so",
    address: "metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s",
    network: "mainnet",
    sha256: "31f0a627dba051a938de650464e55cc5397a4be0fd496929c1f9cf02fe5e9011",
  },
  {
    // Streamflow's vesting program. Devnet runs another build.
    file: "streamflow.so",
    address: "strmRqUCoQUgGUan5YhzUZa6KqdzwX5L6FpUxfmKg5m",
    network: "mainnet",
    sha256: "8d84b7858e7209d390f2b6f8fcda4b1feba30156b7763810be3b3763f46e506a",
  },
  {
    // Marinade's liquid staking program. Devnet runs another build.
    file: "marinade.so",
    address: "MarBmsSgKXdrN1egZf5sqe1TMai9K1rChYNDJgjq7aD",
    network: "mainnet",
    sha256: "296fd550ce78a556ba05dbaff8f8fd6c04fa538bc99f9a0a836e5e430645a3ac",
  },
];

const ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

function base58(bytes) {
  let value = 0n;
  for (const byte of bytes) value = value * 256n + BigInt(byte);
  let out = "";
  for (; value > 0n; value /= 58n) out = ALPHABET[Number(value % 58n)] + out;
  for (const byte of bytes) {
    if (byte !== 0) break;
    out = "1" + out;
  }
  return out;
}

export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

async function accountData(address, network) {
  const rpc = RPC[network];
  const response = await fetch(rpc, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "getAccountInfo",
      params: [address, { encoding: "base64" }],
    }),
  });
  const body = await response.json();
  const value = body.result?.value;
  if (!value) throw new Error(`${address} was not found on ${rpc}: ${JSON.stringify(body.error ?? null)}`);
  return Buffer.from(value.data[0], "base64");
}

/** A program account holds a 4-byte tag and the address of its program data. */
async function download(address, network = "devnet") {
  const program = await accountData(address, network);
  const data = await accountData(base58(program.subarray(4, 36)), network);
  return data.subarray(PROGRAM_DATA_HEADER);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const print = process.argv.includes("--print");
  mkdirSync(OUT, { recursive: true });
  let failed = false;
  for (const program of PROGRAMS) {
    const path = join(OUT, program.file);
    let bytes;
    if (!print && existsSync(path)) {
      bytes = readFileSync(path);
    } else {
      bytes = await download(program.address, program.network);
      if (!print) writeFileSync(path, bytes);
    }
    const found = sha256(bytes);
    if (print) {
      console.log(`${program.file} ${found}${found === program.sha256 ? "" : "  (pinned: " + program.sha256 + ")"}`);
    } else if (found !== program.sha256) {
      failed = true;
      console.error(`error: ${program.file} has hash ${found}, not the pinned ${program.sha256}.`);
      console.error(`       Delete ${path} to download it again. If ${program.address} was upgraded on ${program.network ?? "devnet"},`);
      console.error("       review the change and update the hash in scripts/fetch-programs.mjs.");
    } else {
      console.log(`ok ${program.file}`);
    }
  }
  if (failed) process.exit(1);
}
