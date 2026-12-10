//! The shipped template "Create an Orca pool", against the build of Orca's
//! Whirlpool program that devnet runs.
//!
//! The chain carries copies of two devnet accounts: Orca's config, which
//! the template fills in, and that config's fee tier for tick spacing
//! 32896, the one for pools over the whole price range. The pool is created
//! once with token A's mint sorting first and once with token B's, and the
//! pool, its vaults, the position, the wallet's token accounts and the
//! tick arrays are read back.

use crate::support::templates::TemplateDesk;
use solana_pubkey::Pubkey;
use wallet_core::{
    IdlNetwork, KeypairSigner, WalletSigner, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
};

const ORCA: Pubkey = Pubkey::from_str_const("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc");
const CONFIG: Pubkey = Pubkey::from_str_const("FcrweFY1G9HJAHG5inkGB6pKg1HZ6x9UC2WioAfWrGkR");
/// The tick spacing of a pool that only takes positions over its whole range.
const SPACING: u16 = 32896;
/// The ticks such a position runs between, and where their tick arrays start.
const LOWER_TICK: i32 = -427_648;
const UPPER_TICK: i32 = 427_648;
const LOWER_ARRAY: &str = "-2894848";
const UPPER_ARRAY: &str = "0";

fn token_balance(desk: &TemplateDesk, account: &Pubkey) -> u64 {
    let data = desk.data(account);
    u64::from_le_bytes(data[64..72].try_into().unwrap())
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &ORCA).0
}

fn address_at(data: &[u8], at: usize) -> Pubkey {
    Pubkey::new_from_array(data[at..at + 32].try_into().unwrap())
}

fn u128_at(data: &[u8], at: usize) -> u128 {
    u128::from_le_bytes(data[at..at + 16].try_into().unwrap())
}

fn i32_at(data: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

/// Two new mint keys, the first sorting before the second or after it.
fn mints(a_first: bool) -> (KeypairSigner, KeypairSigner) {
    loop {
        let (a, b) = (KeypairSigner::new_random(), KeypairSigner::new_random());
        if (a.pubkey() < b.pubkey()) == a_first {
            return (a, b);
        }
    }
}

/// Creates a pool of 1.5 of token A (6 decimals, of a supply of 10) and 2 of
/// token B (9 decimals, of a supply of 5), and reads everything back.
fn a_pool_is_created(a_first: bool) {
    let desk = TemplateDesk::new(
        IdlNetwork::Devnet,
        &[(ORCA, "orca_whirlpool.so")],
        &["orca-whirlpool.json"],
    );
    let me = desk.me();
    let (mint_a, mint_b) = mints(a_first);
    let (a, b) = (mint_a.pubkey(), mint_b.pubkey());
    let (vault_0, vault_1, position_mint) = (
        KeypairSigner::new_random(),
        KeypairSigner::new_random(),
        KeypairSigner::new_random(),
    );
    let landed = desk
        .land(
            "create-orca-pool",
            &[],
            &[
                ("decimals_a", "6".to_string()),
                ("decimals_b", "9".to_string()),
                ("supply_a", "10".to_string()),
                ("supply_b", "5".to_string()),
                ("deposit_a", "1.5".to_string()),
                ("deposit_b", "2".to_string()),
            ],
            &[
                ("mint_a", &mint_a),
                ("mint_b", &mint_b),
                ("vault_0", &vault_0),
                ("vault_1", &vault_1),
                ("position_mint", &position_mint),
            ],
            &[],
        )
        .unwrap_or_else(|logs| panic!("{logs}"));

    // The pool's address comes from the config, the mints in address order
    // and the tick spacing, whichever mint the form asked for first.
    let (token_0, token_1) = if a < b { (a, b) } else { (b, a) };
    let pool = pda(&[
        b"whirlpool",
        CONFIG.as_ref(),
        token_0.as_ref(),
        token_1.as_ref(),
        &SPACING.to_le_bytes(),
    ]);
    let state = desk.data(&pool);
    assert_eq!(address_at(&state, 8), CONFIG);
    assert_eq!(u16::from_le_bytes([state[41], state[42]]), SPACING);
    assert_eq!(address_at(&state, 101), token_0);
    assert_eq!(address_at(&state, 133), vault_0.pubkey());
    assert_eq!(address_at(&state, 181), token_1);
    assert_eq!(address_at(&state, 213), vault_1.pubkey());

    // It starts at the price the two deposits set: the square root of token
    // 1's deposit over token 0's, in base units, with 64 binary places.
    let deposit = |mint: &Pubkey| -> u64 {
        if *mint == a {
            1_500_000
        } else {
            2_000_000_000
        }
    };
    let ratio = deposit(&token_1) as f64 / deposit(&token_0) as f64;
    let sqrt_price = u128_at(&state, 65);
    let expected = ratio.sqrt() * 2f64.powi(64);
    assert!(
        (sqrt_price as f64 / expected - 1.0).abs() < 1e-12,
        "{sqrt_price} for {expected}"
    );

    // Each vault holds its own token's deposit, in that token's base units,
    // short of at most a few of them, and the wallet keeps the rest of the
    // supply.
    let mine =
        |mint: &Pubkey| wallet_core::spl::associated_token_address(&me, mint, &TOKEN_PROGRAM_ID);
    let supply = |mint: &Pubkey| -> u64 {
        if *mint == a {
            10_000_000
        } else {
            5_000_000_000
        }
    };
    for (mint, vault) in [(token_0, vault_0.pubkey()), (token_1, vault_1.pubkey())] {
        let held = token_balance(&desk, &vault);
        assert!(held <= deposit(&mint), "{held}");
        assert!(
            deposit(&mint) - held <= deposit(&mint) / 10_000_000,
            "{held}"
        );
        assert_eq!(token_balance(&desk, &mine(&mint)), supply(&mint) - held);
    }

    // The wallet holds the position, which runs over the whole range and
    // has all of the pool's liquidity: about the square root of the product
    // of the two deposits.
    let position = pda(&[b"position", position_mint.pubkey().as_ref()]);
    let held = desk.data(&position);
    assert_eq!(address_at(&held, 8), pool);
    assert_eq!(address_at(&held, 40), position_mint.pubkey());
    assert_eq!(i32_at(&held, 88), LOWER_TICK);
    assert_eq!(i32_at(&held, 92), UPPER_TICK);
    let liquidity = u128_at(&held, 72);
    assert_eq!(u128_at(&state, 49), liquidity);
    let whole = (1_500_000u128 * 2_000_000_000u128).isqrt();
    assert!(liquidity <= whole && whole - liquidity <= 1, "{liquidity}");
    let position_account = wallet_core::spl::associated_token_address(
        &me,
        &position_mint.pubkey(),
        &TOKEN_2022_PROGRAM_ID,
    );
    assert_eq!(token_balance(&desk, &position_account), 1);

    // The two tick arrays at the ends of the range, where the program
    // derives them.
    for start in [LOWER_ARRAY, UPPER_ARRAY] {
        let array = pda(&[b"tick_array", pool.as_ref(), start.as_bytes()]);
        assert!(desk.exists(&array), "the tick array starting at {start}");
    }

    let sentences = desk.sentences(&landed.instructions);
    assert_eq!(sentences.len(), 13);
    let create = &sentences[8];
    assert!(create.contains(&pool.to_string()), "{create}");
    assert!(
        create.find(&token_0.to_string()) < create.find(&token_1.to_string()),
        "{create}"
    );
}

#[test]
fn a_pool_is_created_when_token_a_sorts_first() {
    a_pool_is_created(true);
}

#[test]
fn a_pool_is_created_when_token_b_sorts_first() {
    a_pool_is_created(false);
}
