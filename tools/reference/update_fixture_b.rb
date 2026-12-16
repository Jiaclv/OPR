
fixtures_b = {
  1 => { name: 'B-01 To do default renamed', position: 2 },
  2 => { name: 'B-02 In progress moved', position: 5 },
  3 => { name: 'B-03 Closed now colored', color_id: 8 },
  6 => { name: 'B-06 Position zero no color', position: 0, color_id: nil },
  7 => { name: 'B-07 Closed rejected moved', position: 3 },
  12 => { name: 'B-12 Closed renamed', default_done_ratio: 90 }
}
fixtures_b.each do |id, attrs|
  attrs = attrs.merge(updated_at: Time.now.utc)
  Status.find(id).update_columns(attrs)
end
puts 'DATASET_B_APPLIED'
