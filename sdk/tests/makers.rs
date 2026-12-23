//! A bundle's parts made by something beside the library (`parts::PartMaker`), as a web page
//! has its workers make them: the bundle is the one the library makes by itself, whatever
//! order the parts come back in; no more are asked for than the maker makes at a time; a
//! part that was not made, or is another size than it has, ends the upload and is never made
//! up for by the library; and the maker is let go on every way out.

mod support;

use std::future::Future;
use std::path::Path;
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use blindapi::crypto::{Chain, KeyMaker, Secret, Seeds};
use blindapi::parts::{hash_of, make_part, Hashing, Making, PartMaker, PartOrder};
use blindapi::store::{self, Memory};
use blindapi::{Core, Error, Progress, Store};
use support::bench::Bench;
use support::fake::{self, Fake};
use support::{chain, secret_name};

const WHOLE: &str = "full 5 25 125\nmodel 0\n";
const FIRST: &str = "full 5\nmodel 0\n";

/// How the makers of a test are to answer, and what was asked of them.
#[derive(Default)]
struct Workshop {
    width: usize,
    fail: Option<u32>,
    cut: Option<u32>,
    /// Hash the parts here, this many of them rightly.
    hashes: Option<usize>,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    /// The parts asked for, in order, and the parts answered.
    asked: Vec<u32>,
    answered: Vec<u32>,
    /// What was given to be hashed, in order.
    hashed: Vec<Vec<u8>>,
    /// Orders that are out, and the most of them there ever were.
    out: usize,
    most: usize,
    /// Every order's secret and root.
    keys: Vec<(Vec<u8>, [u8; 32])>,
    /// Makers lent, and makers let go.
    lent: usize,
    let_go: usize,
}

impl Workshop {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }
}

struct Maker(Arc<Workshop>);

impl Drop for Maker {
    fn drop(&mut self) {
        self.0.seen().let_go += 1;
    }
}

/// An order that is out, until it is answered or given up.
struct Out(Arc<Workshop>);

impl Drop for Out {
    fn drop(&mut self) {
        self.0.seen().out -= 1;
    }
}

/// Ready after it was asked this many times.
struct Asked(u32);

impl Future for Asked {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if self.0 == 0 {
            return Poll::Ready(());
        }
        self.0 -= 1;
        Poll::Pending
    }
}

impl PartMaker for Maker {
    fn width(&self) -> usize {
        self.0.width
    }

    fn make(&self, order: PartOrder) -> Making {
        {
            let mut seen = self.0.seen();
            seen.asked.push(order.number);
            seen.keys.push((order.secret.to_vec(), *order.root));
            seen.out += 1;
            seen.most = seen.most.max(seen.out);
        }
        let out = Out(self.0.clone());
        Box::pin(async move {
            // An odd part takes longer than the even one asked for after it.
            Asked(if order.number % 2 == 1 { 9 } else { 2 }).await;
            out.0.seen().answered.push(order.number);
            if out.0.fail == Some(order.number) {
                return Err("the worker ended".into());
            }
            let mut bytes = make_part(&order)?;
            if out.0.cut == Some(order.number) {
                bytes.pop();
            }
            Ok(bytes)
        })
    }

    fn hash<'a>(&'a self, bytes: &'a [u8]) -> Hashing<'a> {
        Box::pin(async move {
            let mut hash = hash_of(bytes);
            if let Some(right) = self.0.hashes {
                Asked(3).await;
                let mut seen = self.0.seen();
                seen.hashed.push(bytes.to_vec());
                if seen.hashed.len() > right {
                    hash[0] ^= 1;
                }
            }
            Ok(hash)
        })
    }
}

fn driven<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            return value;
        }
    }
}

/// A device with the workshop's makers to lend, if there is one.
fn core<'a>(fake: &'a Fake, shop: Option<&Arc<Workshop>>, memory: &'a mut Memory) -> Core<&'a Fake, &'a mut Memory> {
    let mut core = Core::new(fake::BASE, fake, memory).unwrap();
    if let Some(shop) = shop.cloned() {
        core = core.with_part_maker(Box::new(move || {
            shop.seen().lent += 1;
            let maker: Box<dyn PartMaker> = Box::new(Maker(shop.clone()));
            Box::pin(std::future::ready(Some(maker)))
        }));
    }
    core.sign(blindapi::Token::new(fake::TOKEN));
    core
}

/// The keys of `whole` in one go, or with `first` the ones it adds to that file: made with
/// nothing of what is tested here.
fn in_one_go(whole: &str, first: Option<&str>, secret: &[u8], root: &[u8; 32]) -> Vec<u8> {
    let chain = Chain::parse(whole).unwrap();
    let secret = Secret::from_bytes(secret, chain.n).unwrap();
    let maker = KeyMaker::new(&chain, &secret, Seeds::for_bundle(root, &chain, &secret)).unwrap();
    let entries = match first {
        Some(first) => maker.rest(&Chain::parse(first).unwrap()).unwrap(),
        None => maker.plan(Path::new("")).unwrap(),
    };
    let mut file = Vec::new();
    let mut stream = maker.stream(&entries);
    while let Some(piece) = stream.next_piece().unwrap() {
        file.extend_from_slice(piece);
    }
    file
}

/// Every order carried the device's own secret and one root, which is returned.
fn root_of(seen: &Seen, secret: &[u8]) -> [u8; 32] {
    assert!(seen.keys.iter().all(|(sent, root)| sent == secret && *root == seen.keys[0].1));
    seen.keys[0].1
}

#[test]
fn a_bundle_made_beside_the_library_is_the_one_it_makes_itself() {
    let first = chain(4, 1, 2, FIRST);
    let bench = Bench::in_two_parts(chain(4, 1, 2, WHOLE), &first);
    let shop = Arc::new(Workshop { width: 3, ..Workshop::default() });
    let mut memory = Memory::new();
    let mut device = core(&bench.fake, Some(&shop), &mut memory);
    let mut told = Vec::new();
    driven(device.set_up(|progress| told.push(progress))).unwrap();
    assert_eq!(told.last(), Some(&Progress::Ready));
    let secret = device.store().get(&secret_name(&bench.params)).unwrap().unwrap();
    assert!(bench.fake.bundle().unwrap() == in_one_go(&first, None, &secret, &root_of(&shop.seen(), &secret)));

    // Each part asked for once, as many at a time as are made at a time, and answered in
    // another order than they were asked for.
    {
        let mut seen = shop.seen();
        let parts = seen.asked.len() as u32;
        assert!(parts > 3, "{parts} parts");
        assert_eq!(seen.asked, (1..=parts).collect::<Vec<_>>());
        assert_ne!(seen.answered, seen.asked);
        assert_eq!((seen.most, seen.out, seen.lent, seen.let_go), (3, 0, 1, 1));
        seen.keys.clear();
    }

    // The rest, from a root of its own.
    driven(device.send_rest(|_| {})).unwrap();
    let seen = shop.seen();
    assert!(bench.fake.rest().unwrap().0 == in_one_go(&bench.params, Some(&first), &secret, &root_of(&seen, &secret)));
    assert_eq!((seen.out, seen.lent, seen.let_go), (0, 2, 2));
}

#[test]
fn a_set_up_given_up_halfway_lets_go_of_the_maker_and_its_orders() {
    let bench = Bench::new();
    let shop = Arc::new(Workshop { width: 3, ..Workshop::default() });
    let mut memory = Memory::new();
    let mut device = core(&bench.fake, Some(&shop), &mut memory);
    {
        let mut set_up = pin!(device.set_up(|_| {}));
        while shop.seen().out < 3 {
            assert!(set_up.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        }
        assert_eq!(shop.seen().let_go, 0);
    }
    let seen = shop.seen();
    assert_eq!((seen.out, seen.let_go), (0, 1));
}

/// A set-up that a maker spoils ends with an error that says so; the library makes no part
/// in its place, and the maker is let go. Without a maker the next set-up carries on from
/// the parts that arrived, and the bundle is still the one of its root.
fn spoiled(shop: Workshop, bad: u32, says: &str) {
    let bench = Bench::new();
    let shop = Arc::new(shop);
    let mut memory = Memory::new();
    let mut device = core(&bench.fake, Some(&shop), &mut memory);
    let why = driven(device.set_up(|_| {}));
    assert!(matches!(&why, Err(Error::Unusable(why)) if why.contains(says)), "{why:?}");
    let seen = shop.seen();
    assert_eq!((seen.out, seen.let_go), (0, 1));
    let (_, arrived) = bench.fake.arrived().unwrap();
    assert!(!arrived.contains(&bad) && !arrived.is_empty());
    assert!(arrived.iter().all(|part| seen.answered.contains(part)), "{arrived:?}, of the makers' {:?}", seen.answered);
    let secret = device.store().get(&secret_name(&bench.params)).unwrap().unwrap();
    let root = root_of(&seen, &secret);
    assert_eq!(device.store().get(&support::kept(store::ROOT)).unwrap().unwrap(), root);

    let mut device = core(&bench.fake, None, &mut memory);
    driven(device.set_up(|_| {})).unwrap();
    assert!(bench.fake.bundle().unwrap() == in_one_go(&bench.params, None, &secret, &root));
}

#[test]
fn a_part_that_was_not_made_ends_the_upload() {
    spoiled(Workshop { width: 2, fail: Some(3), ..Workshop::default() }, 3, "the worker ended");
}

#[test]
fn a_part_of_another_size_ends_the_upload() {
    spoiled(Workshop { width: 2, cut: Some(3), ..Workshop::default() }, 3, "another size");
}

#[test]
fn a_makers_own_hash_is_asked_for_once_a_part_and_of_that_parts_bytes() {
    let bench = Bench::new();
    let shop = Arc::new(Workshop { width: 3, hashes: Some(usize::MAX), ..Workshop::default() });
    let mut memory = Memory::new();
    driven(core(&bench.fake, Some(&shop), &mut memory).set_up(|_| {})).unwrap();
    let seen = shop.seen();
    let mut sent: Vec<(u32, &Vec<u8>)> = seen.answered.iter().copied().zip(&seen.hashed).collect();
    assert_eq!((sent.len(), seen.hashed.len()), (seen.asked.len(), seen.asked.len()));
    sent.sort_by_key(|(number, _)| *number);
    let whole: Vec<u8> = sent.iter().flat_map(|(_, bytes)| bytes.iter().copied()).collect();
    assert!(bench.fake.bundle().unwrap() == whole);
}

#[test]
fn a_part_under_a_wrong_hash_is_refused_by_the_storage() {
    let bench = Bench::new();
    let shop = Arc::new(Workshop { width: 2, hashes: Some(1), ..Workshop::default() });
    let mut memory = Memory::new();
    let why = driven(core(&bench.fake, Some(&shop), &mut memory).set_up(|_| {}));
    assert!(why.is_err());
    println!("{}", why.unwrap_err());
    let (seen, (_, arrived)) = (shop.seen(), bench.fake.arrived().unwrap());
    assert_eq!((arrived, seen.hashed.len(), seen.let_go), (vec![seen.answered[0]], 2, 1));
}

#[test]
fn an_order_for_no_part_of_the_bundle_is_refused() {
    let params = chain(4, 1, 2, FIRST);
    let secret = Secret::fresh(Chain::parse(&params).unwrap().n).to_bytes();
    let order = |number, part_size| PartOrder {
        params: params.clone(),
        first: None,
        secret: secret.clone().into(),
        root: [7; 32].into(),
        size: 1000,
        part_size,
        number,
    };
    for (number, part_size) in [(0, 100), (11, 100), (1, 0)] {
        assert!(make_part(&order(number, part_size)).is_err());
    }
}
