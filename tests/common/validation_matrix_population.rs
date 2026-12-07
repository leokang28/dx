//! Read already-published synthetic fixtures once per actual selected source, without new jobs.
use dx::{
    application::{
        comparison_market_sources::ComparisonMarketRepository,
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_price_sources::ComparisonPriceRepository,
        comparison_runs::ComparisonRepository,
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_protocol::ValidationProtocolRequest,
        validation_strata_population::{ValidationStrataCollector, ValidationStrataPopulation},
        validation_stratification::ValidationStratificationDay,
    },
    infrastructure::facts::PgStore,
};

pub(super) struct Collected {
    pub population: ValidationStrataPopulation,
    pub calibrations: Vec<dx::application::validation_calibration::ValidationCalibrationPopulation>,
}
impl Collected {
    pub(super) fn retained_bytes(&self) -> usize {
        self.population.retained_bytes()
            + self
                .calibrations
                .iter()
                .map(|c| c.retained_bytes())
                .sum::<usize>()
    }
}

pub(super) async fn collect(
    pool: &sqlx::PgPool,
    request: &ValidationProtocolRequest,
    original: super::validation_sensitivity::Original<'_>,
    reserved: usize,
) -> Collected {
    let reader = PgStore::new(pool.clone());
    let reg = reader
        .comparison_registration(original.source.view().context.job_id)
        .await
        .unwrap();
    let mut collector = ValidationStrataCollector::new(
        request,
        original.source,
        original.dependencies,
        0,
        reserved,
        &|| Ok(()),
    )
    .unwrap();
    let days = serde_json::to_value(reg.header()).unwrap()["days"]
        .as_array()
        .unwrap()
        .len();
    let mut visits = collector.reference_visits();
    for ordinal in 0..days {
        // Preserve the existing default-stack isolation of large original day reader futures.
        let pool = pool.clone();
        let req = reg.request().clone();
        let (prices, market) = tokio::spawn(async move {
            let reader = PgStore::new(pool);
            let prices = reader.comparison_price_day(&req, ordinal).await.unwrap();
            let market = reader.comparison_market_day(&req, ordinal).await.unwrap();
            (prices, market)
        })
        .await
        .unwrap();
        let material = serde_json::to_vec(&(&prices, &market)).unwrap().len();
        let day = ValidationStratificationDay::prepare(
            request,
            original.source,
            &prices,
            &market,
            visits,
            reserved + original.dependencies.retained_bytes() + collector.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        collector
            .accept_day(
                &day,
                day.reference_visits(),
                reserved + material,
                &|| Ok(()),
            )
            .unwrap();
        visits = collector.reference_visits();
    }
    let mut scan = ValidationEvaluationProgress::new(original.source).unwrap();
    let mut calibrations =
        super::validation_release_calibrations::FullCalibrations::new(original.source);
    for ordinal in 0..original.source.view().plan.input_pages().len() {
        let prediction = super::comparison_pages::page(
            &reader,
            &reg,
            original.source.view(),
            original.models,
            ordinal,
        )
        .await;
        let publication = reader
            .comparison_prediction_publication(
                &reg,
                original.models,
                &prediction.prediction,
                reserved,
            )
            .await
            .unwrap();
        let input = reader.comparison_input_page(&reg, ordinal).await.unwrap();
        let page = scan
            .accept(
                &input,
                &prediction,
                &publication,
                reserved
                    + calibrations.retained_bytes()
                    + collector.retained_bytes().unwrap()
                    + original.dependencies.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        drop((input, prediction, publication));
        calibrations.accept(
            &page,
            reserved + collector.retained_bytes().unwrap() + original.dependencies.retained_bytes(),
        );
        collector
            .accept_page(
                &page,
                visits,
                reserved + calibrations.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        visits = collector.reference_visits();
    }
    let scan = scan.finish(&|| Ok(())).unwrap();
    let population = collector
        .finish(
            &scan,
            visits,
            reserved + calibrations.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    let calibrations = calibrations.finish(
        &scan,
        reserved + collector.retained_bytes().unwrap() + population.retained_bytes(),
    );
    Collected {
        population,
        calibrations,
    }
}
