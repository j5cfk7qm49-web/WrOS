"""Run the tagged updater against a test channel or offline bundle."""
import importlib.util
from pathlib import Path
import sys

engine, source = sys.argv[1:]
spec = importlib.util.spec_from_file_location('rc32_engine', engine)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
version_file = Path('/run/rc32-version')
version_file.write_text('0.1.0~rc32\n')
bundle = source if source.startswith('/') else module.fetch_online(
    base_url=source, version_file=version_file)['path']
review = module.review_bundle(bundle, version_file=version_file)
assert review['packages'][0]['from_version'] == '0.1.0~rc32', review
assert review['packages'][0]['to_version'] == '0.1.0~rc33', review
staged = module.stage_update(bundle, review['review_id'], version_file=version_file)
assert staged['status'] == 'staged', staged
applied = module.execute_offline_boot_transaction()
assert applied['status'] == 'completed', applied
