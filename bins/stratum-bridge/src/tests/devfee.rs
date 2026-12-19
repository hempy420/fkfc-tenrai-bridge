use super::*;

const DEVELOPER: &str =
    "dtrai1qyq3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygs45vp8k";
const MINER: &str = "miner-one";
const OTHER: &str = "miner-two";

fn fee(basis_points: u32) -> DevFee {
    DevFee::new(DEVELOPER, AddressNetwork::Development, basis_points).unwrap()
}

/// Mines `blocks` accepted blocks for one address the way a session does and returns how many
/// went to the developer.
fn mine(fee: &DevFee, address: &str, blocks: u64) -> u64 {
    let mut paid = 0;
    for _ in 0..blocks {
        let turn = fee.take_turn(address);
        fee.accepted(address, turn);
        paid += u64::from(turn);
    }
    paid
}

#[test]
fn the_percentage_is_read_in_hundredths_from_0_to_5() {
    assert_eq!(parse_percent("0.5"), Ok(50));
    assert_eq!(parse_percent("0"), Ok(0));
    assert_eq!(parse_percent("0.0"), Ok(0));
    assert_eq!(parse_percent("1%"), Ok(100));
    assert_eq!(parse_percent(" 5 "), Ok(500));
    assert_eq!(parse_percent("0.01"), Ok(1));
    for wrong in ["", "-0.5", "5.01", "0.005", "nan", "inf", "half", "50"] {
        assert!(parse_percent(wrong).is_err(), "{wrong} was taken");
    }
}

#[test]
fn zero_and_a_network_without_an_address_mean_no_fee() {
    assert!(
        DevFee::for_network(AddressNetwork::Mainnet, 0)
            .unwrap()
            .is_none()
    );
    assert!(DevFee::new(DEVELOPER, AddressNetwork::Development, 0).is_err());
    assert!(DevFee::new(DEVELOPER, AddressNetwork::Development, 501).is_err());
    // A development address is not a mainnet address.
    assert!(DevFee::new(DEVELOPER, AddressNetwork::Mainnet, 50).is_err());
    assert!(DevFee::new("not an address", AddressNetwork::Development, 50).is_err());
}

#[test]
fn half_a_percent_is_the_200th_block_and_never_an_earlier_one() {
    let fee = fee(50);
    assert_eq!(fee.every(), 200);
    assert_eq!(
        mine(&fee, MINER, 199),
        0,
        "a fee block before 199 of the miner's own"
    );
    assert!(fee.take_turn(MINER), "the 200th block is the developer's");
    fee.accepted(MINER, true);
    assert_eq!(mine(&fee, MINER, 199), 0);
    assert_eq!(mine(&fee, MINER, 1), 1);
    assert_eq!((fee.miner_blocks(), fee.fee_blocks()), (398, 2));
}

#[test]
fn over_many_blocks_the_fee_is_the_set_share_and_not_more() {
    for (basis_points, blocks) in [
        (50, 100_000_u64),
        (1, 100_000),
        (100, 30_000),
        (500, 30_000),
    ] {
        let fee = fee(basis_points);
        let paid = mine(&fee, MINER, blocks);
        let most = blocks * u64::from(basis_points) / 10_000;
        assert!(paid <= most, "{basis_points}: {paid} of {blocks}");
        assert!(paid + 1 >= most, "{basis_points}: {paid} of {blocks}");
    }
}

#[test]
fn every_address_pays_for_its_own_blocks() {
    let fee = fee(50);
    assert_eq!(mine(&fee, MINER, 199), 0);
    // The other address has found nothing: it owes nothing, however much the first one found.
    assert!(!fee.take_turn(OTHER));
    assert_eq!(mine(&fee, OTHER, 100), 0);
    assert!(fee.take_turn(MINER));
}

#[test]
fn one_session_of_an_address_holds_the_turn() {
    let fee = fee(50);
    mine(&fee, MINER, 199);
    assert!(fee.take_turn(MINER));
    assert!(!fee.take_turn(MINER), "a second session took the same turn");
    // The session left without a block: the next one takes the turn.
    fee.release_turn(MINER);
    assert!(fee.take_turn(MINER));
    // Its fee block was found but the node has not answered: nobody else starts another.
    assert!(!fee.take_turn(MINER));
    // The node refused it: the turn is open again, and the ledger did not count it.
    fee.release_turn(MINER);
    assert_eq!(fee.fee_blocks(), 0);
    assert!(fee.take_turn(MINER));
    fee.accepted(MINER, true);
    assert_eq!(fee.fee_blocks(), 1);
    assert!(
        !fee.take_turn(MINER),
        "a second fee block right after the first"
    );
}

#[test]
fn blocks_the_miner_finds_during_the_turn_are_counted_as_the_miners() {
    let fee = fee(50);
    mine(&fee, MINER, 199);
    assert!(fee.take_turn(MINER));
    // Another rig of the same address keeps finding its own blocks meanwhile.
    for _ in 0..500 {
        fee.accepted(MINER, false);
    }
    fee.accepted(MINER, true);
    // 699 own blocks cover three fee blocks; one is paid, two are due, one at a time.
    assert_eq!(mine(&fee, MINER, 2), 2);
    assert_eq!(mine(&fee, MINER, 90), 0);
}

#[test]
fn the_test_rate_is_refused_on_mainnet() {
    assert!(DevFee::for_test(DEVELOPER, AddressNetwork::Mainnet, 5_000).is_err());
    let fee = DevFee::for_test(DEVELOPER, AddressNetwork::Development, 5_000).unwrap();
    // Half: the miner's block, then the developer's, in turn.
    assert_eq!(mine(&fee, MINER, 6), 3);
    assert!(
        !DevFee::for_test(DEVELOPER, AddressNetwork::Development, 5_000)
            .unwrap()
            .take_turn(MINER)
    );
}

#[test]
fn the_developer_address_pays_itself_no_fee() {
    let fee = fee(500);
    assert_eq!(mine(&fee, DEVELOPER, 1_000), 0);
}

#[test]
fn the_mainnet_fee_address_is_a_mining_address_of_mainnet() {
    let fee = DevFee::for_network(AddressNetwork::Mainnet, DEFAULT_BASIS_POINTS)
        .unwrap()
        .expect("mainnet has a fee address");
    assert_eq!(fee.address(), DEV_FEE_ADDRESS_MAINNET);
    assert_eq!(fee.every(), 200);
    assert!(
        DevFee::for_network(AddressNetwork::Development, DEFAULT_BASIS_POINTS)
            .unwrap()
            .is_none()
    );
}
