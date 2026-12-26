# frozen_string_literal: true

require_relative "lib/todayaimail"

Gem::Specification.new do |spec|
  spec.name = "todayaimail"
  spec.version = TodayAIMail::VERSION
  spec.authors = ["Yuurisan"]
  spec.summary = "Read your Gmail inbox and grab verification codes from Ruby, " \
                 "through a TodayAI Mail server you run yourself."
  spec.description = "A thin standard library client for a running TodayAI Mail " \
                     "server. It speaks the server API with your api key attached " \
                     "and hands back plain hashes exactly as the server sends them, " \
                     "including the otp and urls extracted from every message."
  spec.homepage = "https://github.com/Yuurisan-N1/TodayAI-Mail"
  spec.license = "AGPL-3.0-or-later"
  spec.required_ruby_version = ">= 3.0"

  spec.metadata["homepage_uri"] = spec.homepage
  spec.metadata["source_code_uri"] = spec.homepage
  spec.metadata["rubygems_mfa_required"] = "true"

  spec.files = Dir["lib/**/*.rb", "examples/*.rb", "README.md", "LICENSE"]
  spec.require_paths = ["lib"]
end
