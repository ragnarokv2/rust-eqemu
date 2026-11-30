use eq_formulas::exp::{GroupMember, SplitTarget, con};
use eq_formulas::{Formulas, Mob, Rules, Vanilla};

struct WrappedMob(Mob, i32);

impl AsRef<Mob> for WrappedMob {
    fn as_ref(&self) -> &Mob {
        &self.0
    }
}

struct WrappedRules(Rules, u32);

impl AsRef<Rules> for WrappedRules {
    fn as_ref(&self) -> &Rules {
        &self.0
    }
}

struct Override;

impl Formulas for Override {
    type M = WrappedMob;
    type R = WrappedRules;

    fn max_stat(&self, mob: &Self::M, _rules: &Self::R) -> i32 {
        mob.1
    }

    fn level_con(&self, rules: &Self::R, _level: u8, _other: u8) -> u32 {
        rules.1
    }
}

#[test]
fn nested_formulas_use_overrides_and_wrapped_inputs() {
    let mut mob = Mob::default();
    mob.pp.str = 200;
    let rules = WrappedRules(Rules::default(), con::GRAY);
    assert_eq!(Override.calc_str(&WrappedMob(mob, 123), &rules), 123);

    let members = [Some(GroupMember {
        level: 50,
        is_client: true,
    })];
    let target = SplitTarget {
        level: 50,
        merchant_type: 0,
        owner_is_client: false,
    };
    assert_eq!(
        Vanilla
            .group_split_exp(&rules.0, 500, &members, 1, 50, target)
            .len(),
        1
    );
    assert!(
        Override
            .group_split_exp(&rules, 500, &members, 1, 50, target)
            .is_empty()
    );
}
