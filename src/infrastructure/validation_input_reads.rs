//! One read-only original snapshot and a request-local shared meter, including every page reread.
use super::{
    comparison_read_meter::{ComparisonReadMeter, Retained},
    facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
};
use crate::{
    application::{
        comparison_link_sources::ComparisonLinkDay,
        comparison_member_sources::ComparisonMemberDay,
        comparison_prediction_preparation::prepare_comparison_prediction_with_input,
        comparison_samples::size,
        comparison_summary_preparation::budget,
        comparison_work_plan::ComparisonWorkKind,
        error::Result,
        validation_input_reads::{
            ValidationInputQuery, ValidationInputReader, ValidationInputRepository,
            ValidationInputUsage, ValidationMarketDayVisitor, VerifiedValidationInputPage,
            VerifiedValidationInputs, scenario_source,
        },
        validation_registered_sources::RegistrationSourceCheck,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub struct PgValidationInputReader<'a> {
    pub(super) snapshot: HistorySnapshot<'a>,
    inputs: Box<VerifiedValidationInputs>,
    _held: Retained,
    // One original meter supports nested sequential reads. Serialize whole operations,
    // including reservation guards, while allowing the consumer to borrow the original.
    operation: Mutex<()>,
    check: RegistrationSourceCheck<'a>,
}

pub(super) async fn checked<T, F>(
    future: F,
    meter: &ComparisonReadMeter,
    check: RegistrationSourceCheck<'_>,
) -> Result<T>
where
    T: Send,
    F: Future<Output = Result<T>> + Send,
{
    check()?;
    meter.check()?;
    let work = Box::pin(future);
    tokio::pin!(work);
    let mut poll = tokio::time::interval(Duration::from_millis(25));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            result = &mut work => { check()?; meter.check()?; return result; },
            _ = poll.tick() => { check()?; meter.check()?; },
        }
    }
}

impl ValidationInputRepository for PgStore {
    type Reader<'a> = PgValidationInputReader<'a>;

    async fn validation_inputs<'a>(
        &'a self,
        query: ValidationInputQuery<'_>,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self::Reader<'a>> {
        check()?;
        query.comparison.validate()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_input_read_scope").into());
        }
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let base = budget(
            maximum,
            &[
                query.reserved_bytes,
                size(
                    &(query.comparison, query.scenario_id),
                    ValidationRules::baseline().maximum_request_bytes,
                )?,
                65536,
            ],
        )?;
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                // The snapshot stores the external callback, not the local bounded closure.
                // Its meter carries the one original deadline after this opening call returns.
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                PgValidationInputReader::open_in(
                    snapshot,
                    query.protocol_id,
                    query.scenario_id,
                    query.comparison,
                    check,
                )
                .await
            },
            &meter,
            check,
        )
        .await
    }
}

impl<'a> PgValidationInputReader<'a> {
    pub(super) async fn open_in(
        snapshot: HistorySnapshot<'a>,
        protocol_id: uuid::Uuid,
        scenario_id: &str,
        comparison: &crate::application::comparison_queries::ComparisonReadContext,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self> {
        let meter = snapshot.meter.clone();
        let bounded = || {
            check()?;
            meter.check()
        };
        let base = meter.reserved();
        let registration = snapshot.validation_registration(protocol_id).await?;
        scenario_source(registration.document().parent().scenarios(), scenario_id)?;
        let original = {
            let _held = meter.retain(registration.retained_bytes())?;
            super::validation_comparison_original::read_in(&snapshot, comparison, &bounded).await?
        };
        // Pure binding checks also spend this invocation's visits; timer polls do not.
        let verify = || {
            bounded()?;
            meter.charge(0, 1)
        };
        let inputs = VerifiedValidationInputs::from_actual(
            registration,
            original,
            scenario_id,
            base,
            &verify,
        )?;
        Self::from_verified(snapshot, Box::new(inputs), check)
    }

    pub(super) fn from_verified(
        snapshot: HistorySnapshot<'a>,
        inputs: Box<VerifiedValidationInputs>,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self> {
        let meter = &snapshot.meter;
        let held = meter.retain(inputs.retained_bytes())?;
        check()?;
        meter.check()?;
        Ok(PgValidationInputReader {
            snapshot,
            inputs,
            _held: held,
            operation: Mutex::new(()),
            check,
        })
    }
}

impl ValidationInputReader for PgValidationInputReader<'_> {
    fn inputs(&self) -> &VerifiedValidationInputs {
        &self.inputs
    }

    fn usage(&self) -> Result<ValidationInputUsage> {
        let (source_bytes, reference_visits) = self.snapshot.meter.totals()?;
        Ok(ValidationInputUsage {
            source_bytes,
            reference_visits,
        })
    }

    fn check(&self) -> Result<()> {
        (self.check)()?;
        self.snapshot.meter.check()
    }

    async fn attribution_day(
        &self,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> Result<Box<(ComparisonLinkDay, ComparisonMemberDay)>> {
        let _operation = checked(
            async { Ok(self.operation.lock().await) },
            &self.snapshot.meter,
            self.check,
        )
        .await?;
        // Each physical read settles its consumed allowance even when polling cancels it.
        // An outer cancelling future would drop that settlement along with the read.
        Box::pin(super::validation_attribution_input::read_day(
            &self.snapshot,
            &self.inputs,
            ordinal,
            reserved_bytes,
            self.check,
        ))
        .await
    }

    async fn market_days(
        &self,
        reserved_bytes: usize,
        visitor: &mut ValidationMarketDayVisitor<'_>,
    ) -> Result<()> {
        checked(
            async {
                let _operation = self.operation.lock().await;
                super::validation_market_days::visit(
                    &self.snapshot,
                    &self.inputs,
                    reserved_bytes,
                    visitor,
                    self.check,
                )
                .await
            },
            &self.snapshot.meter,
            self.check,
        )
        .await
    }

    async fn page(
        &self,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> Result<VerifiedValidationInputPage> {
        checked(
            self.read_page(ordinal, reserved_bytes),
            &self.snapshot.meter,
            self.check,
        )
        .await
    }

    async fn close(self) -> Result<ValidationInputUsage> {
        self.check()?;
        let usage = self.usage()?;
        let meter = self.snapshot.meter.clone();
        checked(self.snapshot.commit(), &meter, self.check).await?;
        Ok(usage)
    }
}

impl PgValidationInputReader<'_> {
    async fn read_page(
        &self,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> Result<VerifiedValidationInputPage> {
        let _operation = self.operation.lock().await;
        self.check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let meter = &self.snapshot.meter;
        let _caller = meter.retain(reserved_bytes)?;
        let original_held = meter.reserved();
        let original = self.inputs.original();
        let reg = original.origin().registration();
        let view = original.origin().view();
        let models = original.summary().summary.models();
        let index = view.units.iter().find(|unit| matches!(
            unit.unit.work, ComparisonWorkKind::Prediction { input_page, .. } if input_page == ordinal
        )).ok_or_else(|| conflict("validation_input_page"))?;
        // Preparation already counts its borrowed registration/models. They remain charged
        // in the physical meter, while this explicit reservation covers the other live owners.
        let other = meter
            .reserved()
            .checked_sub(size(&(reg, models), maximum)?)
            .ok_or_else(|| conflict("validation_input_workspace"))?;
        let check = || self.check();
        let (prediction, input) = prepare_comparison_prediction_with_input(
            &self.snapshot,
            reg,
            models,
            index.unit.ordinal,
            other,
            &check,
        )
        .await?;
        let input = input.ok_or_else(|| conflict("validation_input_page"))?;
        let input_bytes = size(&input, maximum)?;
        let _input = meter.retain(input_bytes)?;
        let prediction_bytes = size(&prediction, maximum)?;
        let _prediction = meter.retain(prediction_bytes)?;
        let publication = self
            .snapshot
            .prediction_publication_from_input(reg, models, &prediction, &input, other)
            .await?;
        // Application rules bind the physical publication to this actual protocol/source.
        // Its workspace includes all original models, even though they are only borrowed.
        let page = VerifiedValidationInputPage::from_actual(
            &self.inputs,
            *input,
            prediction,
            publication,
            original_held,
            &check,
        )?;
        drop(_prediction);
        drop(_input);
        meter.preflight(page.retained_bytes(), 1)?;
        self.check()?;
        Ok(page)
    }
}
